//! Axum router, extractors, handlers, and middleware for the prototype API.

use std::sync::Arc;
use std::time::Instant;

use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{FromRequest, FromRequestParts, Path, Query, Request, State};
use axum::http::header::{HeaderName, HeaderValue, AUTHORIZATION};
use axum::http::request::Parts;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use factoryboy_core::ActorRole;
use factoryboy_infra::{
    actor_factory_roles, actor_memberships, assign_membership, authenticate_bearer_token,
    bootstrap_admin, constant_time_eq, create_actor, factory_exists, is_ingest_service_actor,
    remove_membership, revoke_actor_tokens, rotate_actor_token, set_ingest_service_actor, ApiError,
    AssetRecord, AuthenticatedActor, BusinessHourEntry, CommandResponse, EngineStore,
    EscalationSettingsRecord, FactoryRecord, HolidayRecord, NotificationOutboxRecord,
    NotificationRecipientRecord, OwnerSummaryScheduleRecord, RateLimitDecision,
    ReportSummaryRecord, TenantRecord, TicketSnapshot, TimelineResponse,
};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::dto::{
    encode_cursor, parse_holiday_date, parse_odk_reporter, resolve_lifecycle_role, AddHolidayBody,
    AssetByQrParams, BootstrapBody, ClaimNotificationsBody, CompletePmItemBody, CreateActorBody,
    CreateAssetBody, CreateFactoryBody, CreateNotificationRecipientBody, CreatePmItemBody,
    CreateTenantBody, CreateTicketBody, DispatchOutcomeBody, ListAssetsParams, ListFactoriesParams,
    ListNotificationsParams, ListOwnerSummaryDeliveriesParams, ListPmItemsParams,
    ListTenantsParams, ListTicketsParams, MembershipBody, OdkSubmissionIngestBody,
    ReplaceBusinessHoursBody, ReportSummaryParams, TransitionBody, UpdateAssetQrBody,
    UpsertEscalationSettingsBody, UpsertOwnerSummaryScheduleBody,
};

/// Shared application state: the infrastructure store and local bootstrap secret.
#[derive(Clone)]
pub struct AppState {
    /// Persistence, Redis, Mongo, and command services.
    pub store: Arc<EngineStore>,
    /// Optional local-only secret enabling the bootstrap admin endpoint.
    pub bootstrap_token: Option<String>,
}

/// HTTP error wrapper implementing `IntoResponse` with the standard JSON shape.
#[derive(Debug)]
pub struct HttpError(pub ApiError);

impl From<ApiError> for HttpError {
    fn from(error: ApiError) -> Self {
        Self(error)
    }
}

impl IntoResponse for HttpError {
    fn into_response(self) -> Response {
        let status =
            StatusCode::from_u16(self.0.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        (status, Json(self.0.to_json())).into_response()
    }
}

/// JSON extractor mapping every rejection to `400 invalid_request`.
pub struct ApiJson<T>(pub T);

impl<S, T> FromRequest<S> for ApiJson<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = HttpError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        match Json::<T>::from_request(req, state).await {
            Ok(Json(value)) => Ok(ApiJson(value)),
            Err(rejection) => Err(HttpError(ApiError::invalid_request(format!(
                "invalid JSON request body: {}",
                json_rejection_message(&rejection)
            )))),
        }
    }
}

/// Path extractor mapping every rejection to `400 invalid_request`.
pub struct ApiPath<T>(pub T);

impl<S, T> FromRequestParts<S> for ApiPath<T>
where
    S: Send + Sync,
    T: DeserializeOwned + Send,
{
    type Rejection = HttpError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        match Path::<T>::from_request_parts(parts, state).await {
            Ok(Path(value)) => Ok(ApiPath(value)),
            Err(rejection) => Err(HttpError(ApiError::invalid_request(format!(
                "invalid path parameter: {}",
                path_rejection_message(&rejection)
            )))),
        }
    }
}

/// Query-string extractor mapping every rejection to `400 invalid_request`.
pub struct ApiQuery<T>(pub T);

impl<S, T> FromRequestParts<S> for ApiQuery<T>
where
    S: Send + Sync,
    T: DeserializeOwned + Send,
{
    type Rejection = HttpError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        match Query::<T>::from_request_parts(parts, state).await {
            Ok(Query(value)) => Ok(ApiQuery(value)),
            Err(rejection) => Err(HttpError(ApiError::invalid_request(format!(
                "invalid query parameters: {}",
                query_rejection_message(&rejection)
            )))),
        }
    }
}

fn json_rejection_message(rejection: &JsonRejection) -> String {
    rejection.body_text()
}

fn path_rejection_message(rejection: &PathRejection) -> String {
    rejection.body_text()
}

fn query_rejection_message(rejection: &QueryRejection) -> String {
    rejection.body_text()
}

/// Parses `Authorization: Bearer <token>` (scheme case-insensitive).
fn parse_bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(AUTHORIZATION)?.to_str().ok()?;
    let mut parts = value.split_whitespace();
    let scheme = parts.next()?;
    let token = parts.next()?;
    if !scheme.eq_ignore_ascii_case("bearer") || parts.next().is_some() {
        return None;
    }
    if token.is_empty() {
        None
    } else {
        Some(token)
    }
}

/// Bearer-token authenticated principal resolved from PostgreSQL.
pub struct AuthActor(pub AuthenticatedActor);

impl FromRequestParts<AppState> for AuthActor {
    type Rejection = HttpError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let token =
            parse_bearer(&parts.headers).ok_or_else(|| HttpError(ApiError::unauthenticated()))?;
        let actor = authenticate_bearer_token(&state.store.pg_pool(), token)
            .await?
            .ok_or_else(|| HttpError(ApiError::unauthenticated()))?;
        Ok(AuthActor(actor))
    }
}

fn require_admin(actor: &AuthActor) -> Result<(), HttpError> {
    if actor.0.is_admin {
        Ok(())
    } else {
        Err(HttpError(ApiError::forbidden_simple(
            "platform admin role required",
        )))
    }
}

/// Admins may read any scope; other actors need a membership in the factory.
async fn require_scope_reader(
    state: &AppState,
    actor: &AuthActor,
    tenant_id: Uuid,
    factory_id: Uuid,
) -> Result<Vec<ActorRole>, HttpError> {
    if actor.0.is_admin {
        return Ok(Vec::new());
    }
    let roles = actor_factory_roles(
        &state.store.pg_pool(),
        &actor.0.actor_id,
        tenant_id,
        factory_id,
    )
    .await?;
    if roles.is_empty() {
        return Err(HttpError(ApiError::forbidden_simple(
            "actor has no membership in this factory",
        )));
    }
    Ok(roles)
}

fn engine_abi_version() -> u32 {
    factoryboy_engine_ffi::engine_abi_version()
}

async fn healthz() -> Json<Value> {
    Json(json!({
        "status": "ok",
        "service": "factoryboy-engine",
        "engine_abi_version": engine_abi_version()
    }))
}

async fn readyz(State(state): State<AppState>) -> Response {
    let version = engine_abi_version();
    let engine_ok = version == factoryboy_engine_ffi::FB_ENGINE_ABI_VERSION;
    let health = state.store.probe_components().await;
    let all_ok = engine_ok && health.postgres && health.redis && health.mongo;
    let ready = engine_ok && health.postgres;

    let (status_text, http_status) = if !ready {
        ("unavailable", StatusCode::SERVICE_UNAVAILABLE)
    } else if all_ok {
        ("ok", StatusCode::OK)
    } else {
        ("degraded", StatusCode::OK)
    };

    let component_text = |ok: bool| if ok { "ok" } else { "unavailable" };
    let body = json!({
        "status": status_text,
        "engine_abi_version": version,
        "components": {
            "engine": component_text(engine_ok),
            "postgres": component_text(health.postgres),
            "redis": component_text(health.redis),
            "mongo": component_text(health.mongo)
        }
    });
    (http_status, Json(body)).into_response()
}

/// Static HTML shell for the lifecycle action page. The page itself holds the
/// bearer token only in sessionStorage and calls the authenticated API.
const ACTION_PAGE_HTML: &str = include_str!("action.html");

async fn action_page() -> Response {
    let mut response = Response::new(axum::body::Body::from(ACTION_PAGE_HTML));
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();
    headers.insert(
        axum::http::header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    headers.insert(
        HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        HeaderName::from_static("referrer-policy"),
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        axum::http::header::CACHE_CONTROL,
        HeaderValue::from_static("no-store"),
    );
    headers.insert(
        HeaderName::from_static("content-security-policy"),
        HeaderValue::from_static(
            "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
        ),
    );
    response
}

/// Returns the authenticated caller's own identity and memberships only.
async fn me(
    State(state): State<AppState>,
    AuthActor(actor): AuthActor,
) -> Result<Json<Value>, HttpError> {
    let memberships = actor_memberships(&state.store.pg_pool(), &actor.actor_id).await?;
    let is_ingest_service =
        is_ingest_service_actor(&state.store.pg_pool(), &actor.actor_id).await?;
    Ok(Json(json!({
        "actor_id": actor.actor_id,
        "is_admin": actor.is_admin,
        "is_ingest_service": is_ingest_service,
        "memberships": memberships
    })))
}

async fn bootstrap(
    State(state): State<AppState>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<BootstrapBody>,
) -> Result<(StatusCode, Json<Value>), HttpError> {
    let Some(configured) = state.bootstrap_token.as_deref() else {
        return Err(HttpError(ApiError::new(
            403,
            "bootstrap_disabled",
            "bootstrap is disabled because FB_BOOTSTRAP_TOKEN is not set",
            json!({}),
        )));
    };
    let presented = parse_bearer(&headers).ok_or_else(|| HttpError(ApiError::unauthenticated()))?;
    if !constant_time_eq(presented, configured) {
        return Err(HttpError(ApiError::unauthenticated()));
    }
    let (actor_id, display_name) = body.into_parts()?;
    let issued =
        bootstrap_admin(&state.store.pg_pool(), &actor_id, display_name.as_deref()).await?;
    Ok((
        StatusCode::OK,
        Json(json!({ "actor": issued.actor, "token": issued.token })),
    ))
}

async fn create_actor_handler(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiJson(body): ApiJson<CreateActorBody>,
) -> Result<(StatusCode, Json<Value>), HttpError> {
    require_admin(&actor)?;
    let (actor_id, display_name, is_admin) = body.into_parts()?;
    let issued = create_actor(
        &state.store.pg_pool(),
        &actor_id,
        display_name.as_deref(),
        is_admin,
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "actor": issued.actor, "token": issued.token })),
    ))
}

async fn rotate_token_handler(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath(actor_id): ApiPath<String>,
) -> Result<Json<Value>, HttpError> {
    require_admin(&actor)?;
    let token = rotate_actor_token(&state.store.pg_pool(), &actor_id).await?;
    Ok(Json(json!({ "actor_id": actor_id, "token": token })))
}

async fn revoke_tokens_handler(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath(actor_id): ApiPath<String>,
) -> Result<Json<Value>, HttpError> {
    require_admin(&actor)?;
    let revoked = revoke_actor_tokens(&state.store.pg_pool(), &actor_id).await?;
    Ok(Json(
        json!({ "actor_id": actor_id, "revoked_tokens": revoked }),
    ))
}

async fn list_memberships_handler(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath(actor_id): ApiPath<String>,
) -> Result<Json<Value>, HttpError> {
    require_admin(&actor)?;
    let memberships = actor_memberships(&state.store.pg_pool(), &actor_id).await?;
    Ok(Json(
        json!({ "actor_id": actor_id, "memberships": memberships }),
    ))
}

async fn set_ingest_service_handler(
    state: &AppState,
    actor: &AuthActor,
    actor_id: &str,
    enabled: bool,
) -> Result<Json<Value>, HttpError> {
    require_admin(actor)?;
    set_ingest_service_actor(&state.store.pg_pool(), actor_id, enabled).await?;
    Ok(Json(json!({
        "actor_id": actor_id,
        "is_ingest_service": enabled
    })))
}

async fn enable_ingest_service_handler(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath(actor_id): ApiPath<String>,
) -> Result<Json<Value>, HttpError> {
    set_ingest_service_handler(&state, &actor, &actor_id, true).await
}

async fn disable_ingest_service_handler(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath(actor_id): ApiPath<String>,
) -> Result<Json<Value>, HttpError> {
    set_ingest_service_handler(&state, &actor, &actor_id, false).await
}

async fn assign_membership_handler(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id)): ApiPath<(Uuid, Uuid)>,
    ApiJson(body): ApiJson<MembershipBody>,
) -> Result<Json<Value>, HttpError> {
    require_admin(&actor)?;
    let (actor_id, role) = body.into_parts()?;
    let (record, created) = assign_membership(
        &state.store.pg_pool(),
        tenant_id,
        factory_id,
        &actor_id,
        role,
    )
    .await?;
    Ok(Json(json!({ "membership": record, "created": created })))
}

async fn remove_membership_handler(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id, actor_id, role)): ApiPath<(Uuid, Uuid, String, String)>,
) -> Result<Json<Value>, HttpError> {
    require_admin(&actor)?;
    let role: ActorRole = match role.as_str() {
        "operator_reporter" => ActorRole::OperatorReporter,
        "supervisor_technician" => ActorRole::SupervisorTechnician,
        "owner_manager" => ActorRole::OwnerManager,
        _ => {
            return Err(HttpError(ApiError::invalid_request(
                "role must be operator_reporter, supervisor_technician, or owner_manager",
            )))
        }
    };
    let removed = remove_membership(
        &state.store.pg_pool(),
        tenant_id,
        factory_id,
        &actor_id,
        role,
    )
    .await?;
    if !removed {
        return Err(HttpError(ApiError::not_found("membership not found")));
    }
    Ok(Json(json!({ "removed": true })))
}

async fn create_tenant(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiJson(body): ApiJson<CreateTenantBody>,
) -> Result<(StatusCode, Json<TenantRecord>), HttpError> {
    require_admin(&actor)?;
    let cmd = body.into_command()?;
    let record = state.store.create_tenant(cmd).await?;
    Ok((StatusCode::CREATED, Json(record)))
}

async fn create_factory(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath(tenant_id): ApiPath<Uuid>,
    ApiJson(body): ApiJson<CreateFactoryBody>,
) -> Result<(StatusCode, Json<FactoryRecord>), HttpError> {
    require_admin(&actor)?;
    let cmd = body.into_command(tenant_id)?;
    let record = state.store.create_factory(cmd).await?;
    Ok((StatusCode::CREATED, Json(record)))
}

async fn create_asset(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id)): ApiPath<(Uuid, Uuid)>,
    ApiJson(body): ApiJson<CreateAssetBody>,
) -> Result<(StatusCode, Json<AssetRecord>), HttpError> {
    require_admin(&actor)?;
    let cmd = body.into_command(tenant_id, factory_id)?;
    let record = state.store.create_asset(cmd).await?;
    Ok((StatusCode::CREATED, Json(record)))
}

async fn list_tenants(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiQuery(params): ApiQuery<ListTenantsParams>,
) -> Result<Json<Value>, HttpError> {
    require_admin(&actor)?;
    let query = params.into_query()?;
    let page = state.store.list_tenants(query).await?;
    let next_cursor = page.next_before.as_ref().map(encode_cursor);
    Ok(Json(json!({
        "tenants": page.tenants,
        "next_cursor": next_cursor
    })))
}

async fn get_tenant(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath(tenant_id): ApiPath<Uuid>,
) -> Result<Json<TenantRecord>, HttpError> {
    require_admin(&actor)?;
    let record = state.store.get_tenant(tenant_id).await?;
    Ok(Json(record))
}

async fn list_factories(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath(tenant_id): ApiPath<Uuid>,
    ApiQuery(params): ApiQuery<ListFactoriesParams>,
) -> Result<Json<Value>, HttpError> {
    require_admin(&actor)?;
    if !state.store.tenant_exists(tenant_id).await? {
        return Err(HttpError(ApiError::not_found("tenant not found")));
    }
    let query = params.into_query(tenant_id)?;
    let page = state.store.list_factories(query).await?;
    let next_cursor = page.next_before.as_ref().map(encode_cursor);
    Ok(Json(json!({
        "factories": page.factories,
        "next_cursor": next_cursor
    })))
}

async fn get_factory(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id)): ApiPath<(Uuid, Uuid)>,
) -> Result<Json<FactoryRecord>, HttpError> {
    if !factory_exists(&state.store.pg_pool(), tenant_id, factory_id).await? {
        return Err(HttpError(ApiError::not_found("factory not found")));
    }
    require_scope_reader(&state, &actor, tenant_id, factory_id).await?;
    let record = state.store.get_factory(tenant_id, factory_id).await?;
    Ok(Json(record))
}

async fn list_assets(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id)): ApiPath<(Uuid, Uuid)>,
    ApiQuery(params): ApiQuery<ListAssetsParams>,
) -> Result<Json<Value>, HttpError> {
    if !factory_exists(&state.store.pg_pool(), tenant_id, factory_id).await? {
        return Err(HttpError(ApiError::not_found("factory not found")));
    }
    require_scope_reader(&state, &actor, tenant_id, factory_id).await?;
    let query = params.into_query(tenant_id, factory_id)?;
    let page = state.store.list_assets(query).await?;
    let next_cursor = page.next_before.as_ref().map(encode_cursor);
    Ok(Json(json!({
        "assets": page.assets,
        "next_cursor": next_cursor
    })))
}

async fn get_asset(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id, asset_id)): ApiPath<(Uuid, Uuid, Uuid)>,
) -> Result<Json<AssetRecord>, HttpError> {
    if !factory_exists(&state.store.pg_pool(), tenant_id, factory_id).await? {
        return Err(HttpError(ApiError::not_found("factory not found")));
    }
    require_scope_reader(&state, &actor, tenant_id, factory_id).await?;
    let record = state
        .store
        .get_asset(tenant_id, factory_id, asset_id)
        .await?;
    Ok(Json(record))
}

async fn get_asset_by_qr(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id)): ApiPath<(Uuid, Uuid)>,
    ApiQuery(params): ApiQuery<AssetByQrParams>,
) -> Result<Json<AssetRecord>, HttpError> {
    if !factory_exists(&state.store.pg_pool(), tenant_id, factory_id).await? {
        return Err(HttpError(ApiError::not_found("factory not found")));
    }
    require_scope_reader(&state, &actor, tenant_id, factory_id).await?;
    let qr_code = params.into_qr_code()?;
    let record = state
        .store
        .get_asset_by_qr(tenant_id, factory_id, &qr_code)
        .await?;
    Ok(Json(record))
}

/// Damaged-QR-label replacement: admin-only, keeps the QR one-to-one within
/// the factory. Asset identity (`id`) is stable, so tickets are unaffected.
async fn replace_asset_qr(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id, asset_id)): ApiPath<(Uuid, Uuid, Uuid)>,
    ApiJson(body): ApiJson<UpdateAssetQrBody>,
) -> Result<Json<AssetRecord>, HttpError> {
    require_admin(&actor)?;
    let qr_code = body.into_qr_code()?;
    let record = state
        .store
        .update_asset_qr(tenant_id, factory_id, asset_id, &qr_code)
        .await?;
    Ok(Json(record))
}

async fn list_notifications(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id)): ApiPath<(Uuid, Uuid)>,
    ApiQuery(params): ApiQuery<ListNotificationsParams>,
) -> Result<Json<Value>, HttpError> {
    if !factory_exists(&state.store.pg_pool(), tenant_id, factory_id).await? {
        return Err(HttpError(ApiError::not_found("factory not found")));
    }
    require_scope_reader(&state, &actor, tenant_id, factory_id).await?;
    let query = params.into_query(tenant_id, factory_id)?;
    let page = state.store.list_notifications(query).await?;
    let next_cursor = page.next_before.as_ref().map(encode_cursor);
    Ok(Json(json!({
        "notifications": page.notifications,
        "next_cursor": next_cursor
    })))
}

/// Lists the configured notification recipients of one factory.
async fn list_notification_recipients(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id)): ApiPath<(Uuid, Uuid)>,
) -> Result<Json<Value>, HttpError> {
    if !factory_exists(&state.store.pg_pool(), tenant_id, factory_id).await? {
        return Err(HttpError(ApiError::not_found("factory not found")));
    }
    require_scope_reader(&state, &actor, tenant_id, factory_id).await?;
    let recipients = state
        .store
        .list_notification_recipients(tenant_id, factory_id)
        .await?;
    Ok(Json(json!({ "recipients": recipients })))
}

/// Adds one notification recipient (admin-only configuration).
async fn create_notification_recipient(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id)): ApiPath<(Uuid, Uuid)>,
    ApiJson(body): ApiJson<CreateNotificationRecipientBody>,
) -> Result<(StatusCode, Json<NotificationRecipientRecord>), HttpError> {
    require_admin(&actor)?;
    let cmd = body.into_command(tenant_id, factory_id)?;
    let record = state.store.create_notification_recipient(cmd).await?;
    Ok((StatusCode::CREATED, Json(record)))
}

/// Removes one notification recipient (admin-only configuration).
async fn delete_notification_recipient(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id, recipient_id)): ApiPath<(Uuid, Uuid, Uuid)>,
) -> Result<Json<Value>, HttpError> {
    require_admin(&actor)?;
    state
        .store
        .delete_notification_recipient(tenant_id, factory_id, recipient_id)
        .await?;
    Ok(Json(json!({ "removed": true })))
}

/// Reads the per-factory escalation settings; 404 until configured.
async fn get_escalation_settings(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id)): ApiPath<(Uuid, Uuid)>,
) -> Result<Json<EscalationSettingsRecord>, HttpError> {
    if !factory_exists(&state.store.pg_pool(), tenant_id, factory_id).await? {
        return Err(HttpError(ApiError::not_found("factory not found")));
    }
    require_scope_reader(&state, &actor, tenant_id, factory_id).await?;
    let record = state
        .store
        .get_escalation_settings(tenant_id, factory_id)
        .await?
        .ok_or_else(|| HttpError(ApiError::not_found("escalation settings not configured")))?;
    Ok(Json(record))
}

/// Inserts or updates the per-factory escalation settings (admin-only).
async fn upsert_escalation_settings(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id)): ApiPath<(Uuid, Uuid)>,
    ApiJson(body): ApiJson<UpsertEscalationSettingsBody>,
) -> Result<Json<EscalationSettingsRecord>, HttpError> {
    require_admin(&actor)?;
    let cmd = body.into_command(tenant_id, factory_id)?;
    let record = state.store.upsert_escalation_settings(cmd).await?;
    Ok(Json(record))
}

/// Lists the business-hour windows of one factory ordered by ISO weekday.
async fn get_business_hours(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id)): ApiPath<(Uuid, Uuid)>,
) -> Result<Json<Value>, HttpError> {
    if !factory_exists(&state.store.pg_pool(), tenant_id, factory_id).await? {
        return Err(HttpError(ApiError::not_found("factory not found")));
    }
    require_scope_reader(&state, &actor, tenant_id, factory_id).await?;
    let entries = state
        .store
        .list_business_hours(tenant_id, factory_id)
        .await?;
    Ok(Json(json!({ "business_hours": entries })))
}

/// Replaces the full business-hours set of one factory (admin-only).
async fn replace_business_hours(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id)): ApiPath<(Uuid, Uuid)>,
    ApiJson(body): ApiJson<ReplaceBusinessHoursBody>,
) -> Result<Json<Value>, HttpError> {
    require_admin(&actor)?;
    let cmd = body.into_command(tenant_id, factory_id)?;
    let entries: Vec<BusinessHourEntry> = state.store.replace_business_hours(cmd).await?;
    Ok(Json(json!({ "business_hours": entries })))
}

/// Lists the holidays of one factory ordered by date.
async fn list_holidays(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id)): ApiPath<(Uuid, Uuid)>,
) -> Result<Json<Value>, HttpError> {
    if !factory_exists(&state.store.pg_pool(), tenant_id, factory_id).await? {
        return Err(HttpError(ApiError::not_found("factory not found")));
    }
    require_scope_reader(&state, &actor, tenant_id, factory_id).await?;
    let holidays = state.store.list_holidays(tenant_id, factory_id).await?;
    Ok(Json(json!({ "holidays": holidays })))
}

/// Adds one factory-local holiday date (admin-only).
async fn add_holiday(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id)): ApiPath<(Uuid, Uuid)>,
    ApiJson(body): ApiJson<AddHolidayBody>,
) -> Result<(StatusCode, Json<HolidayRecord>), HttpError> {
    require_admin(&actor)?;
    let cmd = body.into_command(tenant_id, factory_id)?;
    let record = state.store.add_holiday(cmd).await?;
    Ok((StatusCode::CREATED, Json(record)))
}

/// Removes one factory-local holiday date (admin-only).
async fn delete_holiday(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id, holiday_date)): ApiPath<(Uuid, Uuid, String)>,
) -> Result<Json<Value>, HttpError> {
    require_admin(&actor)?;
    let date = parse_holiday_date(&holiday_date)?;
    state
        .store
        .delete_holiday(tenant_id, factory_id, date)
        .await?;
    Ok(Json(json!({ "removed": true })))
}

/// Leases dispatchable notification rows to the caller in one atomic
/// statement (ADR 0003 decision 1). Pilot callers use a platform-admin
/// token; a dedicated least-privilege dispatcher credential is future
/// hardening. Nothing is cached in Redis.
async fn claim_notifications(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id)): ApiPath<(Uuid, Uuid)>,
    ApiJson(body): ApiJson<ClaimNotificationsBody>,
) -> Result<Json<Value>, HttpError> {
    require_admin(&actor)?;
    if !factory_exists(&state.store.pg_pool(), tenant_id, factory_id).await? {
        return Err(HttpError(ApiError::not_found("factory not found")));
    }
    let (limit, lease_seconds) = body.into_parts()?;
    let claimed = state
        .store
        .claim_notifications(tenant_id, factory_id, limit, lease_seconds)
        .await?;
    let count = claimed.len();
    Ok(Json(json!({ "claimed": claimed, "count": count })))
}

/// Records a dispatcher outcome for one claimed row. `retry` past the
/// attempt budget fails permanently inside the same statement.
async fn record_dispatch_outcome(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id, outbox_id)): ApiPath<(Uuid, Uuid, Uuid)>,
    ApiJson(body): ApiJson<DispatchOutcomeBody>,
) -> Result<Json<NotificationOutboxRecord>, HttpError> {
    require_admin(&actor)?;
    if !factory_exists(&state.store.pg_pool(), tenant_id, factory_id).await? {
        return Err(HttpError(ApiError::not_found("factory not found")));
    }
    let (result, error) = body.into_parts()?;
    let record = state
        .store
        .record_dispatch_outcome(tenant_id, factory_id, outbox_id, &result, error.as_deref())
        .await?;
    Ok(Json(record))
}

/// Creates one PM checklist item for an asset (admin-only register write).
async fn create_pm_item(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id)): ApiPath<(Uuid, Uuid)>,
    ApiJson(body): ApiJson<CreatePmItemBody>,
) -> Result<(StatusCode, Json<factoryboy_infra::PmItemRecord>), HttpError> {
    require_admin(&actor)?;
    if !factory_exists(&state.store.pg_pool(), tenant_id, factory_id).await? {
        return Err(HttpError(ApiError::not_found("factory not found")));
    }
    let cmd = body.into_command(tenant_id, factory_id)?;
    let record = state.store.create_pm_item(cmd).await?;
    Ok((StatusCode::CREATED, Json(record)))
}

/// Lists PM items with optional status/overdue and asset filters.
async fn list_pm_items(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id)): ApiPath<(Uuid, Uuid)>,
    ApiQuery(params): ApiQuery<ListPmItemsParams>,
) -> Result<Json<Value>, HttpError> {
    if !factory_exists(&state.store.pg_pool(), tenant_id, factory_id).await? {
        return Err(HttpError(ApiError::not_found("factory not found")));
    }
    require_scope_reader(&state, &actor, tenant_id, factory_id).await?;
    let query = params.into_query(tenant_id, factory_id)?;
    let page = state.store.list_pm_items(query).await?;
    let next_cursor = page.next_before.as_ref().map(encode_cursor);
    Ok(Json(json!({
        "items": page.items,
        "next_cursor": next_cursor
    })))
}

/// Marks one incomplete PM item done with completion date and completer.
async fn complete_pm_item(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id, pm_item_id)): ApiPath<(Uuid, Uuid, Uuid)>,
    ApiJson(body): ApiJson<CompletePmItemBody>,
) -> Result<Json<factoryboy_infra::PmItemRecord>, HttpError> {
    require_admin(&actor)?;
    if !factory_exists(&state.store.pg_pool(), tenant_id, factory_id).await? {
        return Err(HttpError(ApiError::not_found("factory not found")));
    }
    let cmd = body.into_command(tenant_id, factory_id, pm_item_id)?;
    let record = state.store.complete_pm_item(cmd).await?;
    Ok(Json(record))
}

/// Reads the per-factory owner-summary cadence schedule; 404 until configured.
async fn get_owner_summary_schedule(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id)): ApiPath<(Uuid, Uuid)>,
) -> Result<Json<OwnerSummaryScheduleRecord>, HttpError> {
    if !factory_exists(&state.store.pg_pool(), tenant_id, factory_id).await? {
        return Err(HttpError(ApiError::not_found("factory not found")));
    }
    require_scope_reader(&state, &actor, tenant_id, factory_id).await?;
    let record = state
        .store
        .get_owner_summary_schedule(tenant_id, factory_id)
        .await?
        .ok_or_else(|| HttpError(ApiError::not_found("owner summary schedule not configured")))?;
    Ok(Json(record))
}

/// Inserts or updates the per-factory owner-summary cadence schedule.
async fn upsert_owner_summary_schedule(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id)): ApiPath<(Uuid, Uuid)>,
    ApiJson(body): ApiJson<UpsertOwnerSummaryScheduleBody>,
) -> Result<Json<OwnerSummaryScheduleRecord>, HttpError> {
    require_admin(&actor)?;
    if !factory_exists(&state.store.pg_pool(), tenant_id, factory_id).await? {
        return Err(HttpError(ApiError::not_found("factory not found")));
    }
    let cmd = body.into_command(tenant_id, factory_id)?;
    let record = state.store.upsert_owner_summary_schedule(cmd).await?;
    Ok(Json(record))
}

/// Lists persisted owner-summary delivery snapshots newest first.
async fn list_owner_summary_deliveries(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id)): ApiPath<(Uuid, Uuid)>,
    ApiQuery(params): ApiQuery<ListOwnerSummaryDeliveriesParams>,
) -> Result<Json<Value>, HttpError> {
    if !factory_exists(&state.store.pg_pool(), tenant_id, factory_id).await? {
        return Err(HttpError(ApiError::not_found("factory not found")));
    }
    require_scope_reader(&state, &actor, tenant_id, factory_id).await?;
    let query = params.into_query(tenant_id, factory_id)?;
    let page = state.store.list_owner_summary_deliveries(query).await?;
    let next_cursor = page.next_before.as_ref().map(encode_cursor);
    Ok(Json(json!({
        "deliveries": page.deliveries,
        "next_cursor": next_cursor
    })))
}

/// Owner-summary ticket metrics, aggregated entirely in PostgreSQL and
/// computed fresh per request (no Redis caching, no statics).
async fn report_summary(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id)): ApiPath<(Uuid, Uuid)>,
    ApiQuery(params): ApiQuery<ReportSummaryParams>,
) -> Result<Json<ReportSummaryRecord>, HttpError> {
    if !factory_exists(&state.store.pg_pool(), tenant_id, factory_id).await? {
        return Err(HttpError(ApiError::not_found("factory not found")));
    }
    require_scope_reader(&state, &actor, tenant_id, factory_id).await?;
    let query = params.into_query(tenant_id, factory_id)?;
    let record = state.store.report_summary(query).await?;
    Ok(Json(record))
}

async fn create_ticket(
    State(state): State<AppState>,
    AuthActor(actor): AuthActor,
    ApiPath((tenant_id, factory_id)): ApiPath<(Uuid, Uuid)>,
    ApiJson(body): ApiJson<CreateTicketBody>,
) -> Result<Response, HttpError> {
    if !factory_exists(&state.store.pg_pool(), tenant_id, factory_id).await? {
        return Err(HttpError(ApiError::not_found("factory not found")));
    }
    let roles = actor_factory_roles(
        &state.store.pg_pool(),
        &actor.actor_id,
        tenant_id,
        factory_id,
    )
    .await?;
    let role = resolve_lifecycle_role(
        body.actor_id.clone(),
        body.actor_role.clone(),
        &actor.actor_id,
        &roles,
    )?;
    let cmd = body.into_command(tenant_id, factory_id, actor.actor_id, role)?;
    let response = state.store.create_ticket(cmd).await?;
    Ok(command_response_to_http(response))
}

/// Dedicated ODK submission ingestion boundary (n8n-forwarded). Raw evidence
/// stays in ODK Central; only the minimal ticket references are accepted and
/// the ticket event ID is derived from the submission ID for idempotent
/// redelivery.
async fn ingest_odk_submission(
    State(state): State<AppState>,
    AuthActor(actor): AuthActor,
    ApiPath((tenant_id, factory_id)): ApiPath<(Uuid, Uuid)>,
    ApiJson(body): ApiJson<OdkSubmissionIngestBody>,
) -> Result<Response, HttpError> {
    if !factory_exists(&state.store.pg_pool(), tenant_id, factory_id).await? {
        return Err(HttpError(ApiError::not_found("factory not found")));
    }
    let roles = actor_factory_roles(
        &state.store.pg_pool(),
        &actor.actor_id,
        tenant_id,
        factory_id,
    )
    .await?;
    let role = resolve_lifecycle_role(
        body.actor_id.clone(),
        body.actor_role.clone(),
        &actor.actor_id,
        &roles,
    )?;
    let reporter = parse_odk_reporter(body.reporter.as_deref())?;
    let (attributed_actor, attributed_role) = match reporter {
        None => (actor.actor_id.clone(), role),
        Some(code) if code == actor.actor_id => (code, role),
        Some(code) => {
            if !is_ingest_service_actor(&state.store.pg_pool(), &actor.actor_id).await? {
                return Err(HttpError(ApiError::forbidden_simple(
                    "only an ingest-service actor may attribute a submission to a different reporter",
                )));
            }
            let reporter_roles =
                actor_factory_roles(&state.store.pg_pool(), &code, tenant_id, factory_id).await?;
            if !reporter_roles.contains(&ActorRole::OperatorReporter) {
                return Err(HttpError(ApiError::invalid_request(
                    "reporter must be an actor holding operator_reporter in this factory",
                )));
            }
            (code, ActorRole::OperatorReporter)
        }
    };
    let cmd = body.into_command(tenant_id, factory_id, attributed_actor, attributed_role)?;
    let response = state.store.create_ticket(cmd).await?;
    Ok(command_response_to_http(response))
}

async fn transition_ticket(
    State(state): State<AppState>,
    AuthActor(actor): AuthActor,
    ApiPath((tenant_id, factory_id, ticket_id)): ApiPath<(Uuid, Uuid, Uuid)>,
    ApiJson(body): ApiJson<TransitionBody>,
) -> Result<Response, HttpError> {
    if !factory_exists(&state.store.pg_pool(), tenant_id, factory_id).await? {
        return Err(HttpError(ApiError::not_found("factory not found")));
    }
    let roles = actor_factory_roles(
        &state.store.pg_pool(),
        &actor.actor_id,
        tenant_id,
        factory_id,
    )
    .await?;
    let role = resolve_lifecycle_role(
        body.actor_id.clone(),
        body.actor_role.clone(),
        &actor.actor_id,
        &roles,
    )?;
    let cmd = body.into_command(tenant_id, factory_id, ticket_id, actor.actor_id, role)?;
    let response = state.store.transition_ticket(cmd).await?;
    Ok(command_response_to_http(response))
}

async fn list_tickets(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id)): ApiPath<(Uuid, Uuid)>,
    ApiQuery(params): ApiQuery<ListTicketsParams>,
) -> Result<Json<Value>, HttpError> {
    if !factory_exists(&state.store.pg_pool(), tenant_id, factory_id).await? {
        return Err(HttpError(ApiError::not_found("factory not found")));
    }
    require_scope_reader(&state, &actor, tenant_id, factory_id).await?;
    let query = params.into_query(tenant_id, factory_id)?;
    let page = state.store.list_tickets(query).await?;
    let next_cursor = page.next_before.as_ref().map(encode_cursor);
    Ok(Json(json!({
        "tickets": page.tickets,
        "next_cursor": next_cursor
    })))
}

async fn get_ticket(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id, ticket_id)): ApiPath<(Uuid, Uuid, Uuid)>,
) -> Result<Json<TicketSnapshot>, HttpError> {
    require_scope_reader(&state, &actor, tenant_id, factory_id).await?;
    let snapshot = state
        .store
        .get_ticket(tenant_id, factory_id, ticket_id)
        .await?;
    Ok(Json(snapshot))
}

async fn get_timeline(
    State(state): State<AppState>,
    actor: AuthActor,
    ApiPath((tenant_id, factory_id, ticket_id)): ApiPath<(Uuid, Uuid, Uuid)>,
) -> Result<Json<TimelineResponse>, HttpError> {
    require_scope_reader(&state, &actor, tenant_id, factory_id).await?;
    let response = state
        .store
        .get_timeline(tenant_id, factory_id, ticket_id)
        .await?;
    Ok(Json(response))
}

async fn not_found_fallback() -> HttpError {
    HttpError(ApiError::not_found("route not found"))
}

async fn method_not_allowed_fallback() -> HttpError {
    HttpError(ApiError::new(
        405,
        "invalid_request",
        "method not allowed",
        json!({}),
    ))
}

fn command_response_to_http(response: CommandResponse) -> Response {
    let CommandResponse {
        http_status,
        mut body,
        replayed,
    } = response;
    if body.get("error").is_none() {
        if let Some(object) = body.as_object_mut() {
            object.insert("replayed".to_string(), Value::Bool(replayed));
        }
    }
    let status = StatusCode::from_u16(http_status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut http_response = (status, Json(body)).into_response();
    if replayed {
        http_response.headers_mut().insert(
            HeaderName::from_static("idempotent-replay"),
            HeaderValue::from_static("true"),
        );
    }
    http_response
}

/// Extracts a per-tenant rate-limit scope from `/v1/tenants/{uuid}...`.
fn tenant_scope(path: &str) -> Option<String> {
    let rest = path.strip_prefix("/v1/tenants/")?;
    let segment = rest.split('/').next()?;
    Uuid::parse_str(segment).ok().map(|id| id.to_string())
}

async fn rate_limit_middleware(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    let path = req.uri().path().to_string();
    if path == "/v1" || path.starts_with("/v1/") {
        let scope = tenant_scope(&path).unwrap_or_else(|| "global".to_string());
        match state.store.check_rate_limit(&scope).await {
            RateLimitDecision::Allowed => {}
            RateLimitDecision::Limited {
                retry_after_seconds,
            } => {
                let error = ApiError::rate_limited(retry_after_seconds);
                let status =
                    StatusCode::from_u16(error.status).unwrap_or(StatusCode::TOO_MANY_REQUESTS);
                let mut response = (status, Json(error.to_json())).into_response();
                if let Ok(value) = HeaderValue::from_str(&retry_after_seconds.to_string()) {
                    response
                        .headers_mut()
                        .insert(HeaderName::from_static("retry-after"), value);
                }
                return response;
            }
        }
    }
    next.run(req).await
}

async fn log_requests(req: Request, next: Next) -> Response {
    let method: Method = req.method().clone();
    let path = req.uri().path().to_string();
    let started = Instant::now();
    let response = next.run(req).await;
    tracing::info!(
        method = %method,
        path = %path,
        status = response.status().as_u16(),
        elapsed_ms = started.elapsed().as_millis() as u64,
        "request"
    );
    response
}

/// Builds the full router with rate limiting and request logging.
pub fn build_router(state: AppState) -> Router {
    let router = Router::new()
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz))
        .route("/action", get(action_page))
        .route("/v1/me", get(me))
        .route("/v1/auth/bootstrap", post(bootstrap))
        .route("/v1/actors", post(create_actor_handler))
        .route("/v1/actors/{actor_id}/tokens/rotate", post(rotate_token_handler))
        .route("/v1/actors/{actor_id}/tokens/revoke", post(revoke_tokens_handler))
        .route(
            "/v1/actors/{actor_id}/ingest-service",
            post(enable_ingest_service_handler).delete(disable_ingest_service_handler),
        )
        .route(
            "/v1/actors/{actor_id}/memberships",
            get(list_memberships_handler),
        )
        .route("/v1/tenants", get(list_tenants).post(create_tenant))
        .route("/v1/tenants/{tenant_id}", get(get_tenant))
        .route(
            "/v1/tenants/{tenant_id}/factories",
            get(list_factories).post(create_factory),
        )
        .route(
            "/v1/tenants/{tenant_id}/factories/{factory_id}",
            get(get_factory),
        )
        .route(
            "/v1/tenants/{tenant_id}/factories/{factory_id}/memberships",
            post(assign_membership_handler),
        )
        .route(
            "/v1/tenants/{tenant_id}/factories/{factory_id}/memberships/{actor_id}/{role}",
            delete(remove_membership_handler),
        )
        .route(
            "/v1/tenants/{tenant_id}/factories/{factory_id}/assets",
            get(list_assets).post(create_asset),
        )
        .route(
            "/v1/tenants/{tenant_id}/factories/{factory_id}/assets/by-qr",
            get(get_asset_by_qr),
        )
        .route(
            "/v1/tenants/{tenant_id}/factories/{factory_id}/assets/{asset_id}",
            get(get_asset).patch(replace_asset_qr),
        )
        .route(
            "/v1/tenants/{tenant_id}/factories/{factory_id}/notifications",
            get(list_notifications),
        )
        .route(
            "/v1/tenants/{tenant_id}/factories/{factory_id}/notifications/claim",
            post(claim_notifications),
        )
        .route(
            "/v1/tenants/{tenant_id}/factories/{factory_id}/notifications/{outbox_id}/outcome",
            post(record_dispatch_outcome),
        )
        .route(
            "/v1/tenants/{tenant_id}/factories/{factory_id}/notifications/recipients",
            get(list_notification_recipients).post(create_notification_recipient),
        )
        .route(
            "/v1/tenants/{tenant_id}/factories/{factory_id}/notifications/recipients/{recipient_id}",
            delete(delete_notification_recipient),
        )
        .route(
            "/v1/tenants/{tenant_id}/factories/{factory_id}/escalation-settings",
            get(get_escalation_settings).put(upsert_escalation_settings),
        )
        .route(
            "/v1/tenants/{tenant_id}/factories/{factory_id}/business-hours",
            get(get_business_hours).put(replace_business_hours),
        )
        .route(
            "/v1/tenants/{tenant_id}/factories/{factory_id}/holidays",
            get(list_holidays).post(add_holiday),
        )
        .route(
            "/v1/tenants/{tenant_id}/factories/{factory_id}/holidays/{holiday_date}",
            delete(delete_holiday),
        )
        .route(
            "/v1/tenants/{tenant_id}/factories/{factory_id}/pm-items",
            get(list_pm_items).post(create_pm_item),
        )
        .route(
            "/v1/tenants/{tenant_id}/factories/{factory_id}/pm-items/{pm_item_id}/complete",
            post(complete_pm_item),
        )
        .route(
            "/v1/tenants/{tenant_id}/factories/{factory_id}/reports/summary",
            get(report_summary),
        )
        .route(
            "/v1/tenants/{tenant_id}/factories/{factory_id}/reports/summary/schedule",
            get(get_owner_summary_schedule).put(upsert_owner_summary_schedule),
        )
        .route(
            "/v1/tenants/{tenant_id}/factories/{factory_id}/reports/summary/deliveries",
            get(list_owner_summary_deliveries),
        )
        .route(
            "/v1/tenants/{tenant_id}/factories/{factory_id}/ingest/odk/submissions",
            post(ingest_odk_submission),
        )
        .route(
            "/v1/tenants/{tenant_id}/factories/{factory_id}/tickets",
            get(list_tickets).post(create_ticket),
        )
        .route(
            "/v1/tenants/{tenant_id}/factories/{factory_id}/tickets/{ticket_id}/transitions",
            post(transition_ticket),
        )
        .route(
            "/v1/tenants/{tenant_id}/factories/{factory_id}/tickets/{ticket_id}",
            get(get_ticket),
        )
        .route(
            "/v1/tenants/{tenant_id}/factories/{factory_id}/tickets/{ticket_id}/timeline",
            get(get_timeline),
        )
        .fallback(not_found_fallback)
        .method_not_allowed_fallback(method_not_allowed_fallback)
        .with_state(state.clone());

    router
        .layer(middleware::from_fn_with_state(state, rate_limit_middleware))
        .layer(middleware::from_fn(log_requests))
}

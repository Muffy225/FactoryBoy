//! Axum router, extractors, handlers, and middleware for the prototype API.

use std::sync::Arc;
use std::time::Instant;

use axum::extract::rejection::{JsonRejection, PathRejection};
use axum::extract::{FromRequest, FromRequestParts, Path, Request, State};
use axum::http::header::{HeaderName, HeaderValue};
use axum::http::request::Parts;
use axum::http::{Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use factoryboy_infra::{
    ApiError, AssetRecord, CommandResponse, EngineStore, FactoryRecord, RateLimitDecision,
    TenantRecord, TicketSnapshot, TimelineResponse,
};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::dto::{
    CreateAssetBody, CreateFactoryBody, CreateTenantBody, CreateTicketBody, TransitionBody,
};

/// Shared application state: the infrastructure store.
#[derive(Clone)]
pub struct AppState {
    /// Persistence, Redis, Mongo, and command services.
    pub store: Arc<EngineStore>,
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
        let status = StatusCode::from_u16(self.0.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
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

fn json_rejection_message(rejection: &JsonRejection) -> String {
    rejection.body_text()
}

fn path_rejection_message(rejection: &PathRejection) -> String {
    rejection.body_text()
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

async fn create_tenant(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<CreateTenantBody>,
) -> Result<(StatusCode, Json<TenantRecord>), HttpError> {
    let cmd = body.into_command()?;
    let record = state.store.create_tenant(cmd).await?;
    Ok((StatusCode::CREATED, Json(record)))
}

async fn create_factory(
    State(state): State<AppState>,
    ApiPath(tenant_id): ApiPath<Uuid>,
    ApiJson(body): ApiJson<CreateFactoryBody>,
) -> Result<(StatusCode, Json<FactoryRecord>), HttpError> {
    let cmd = body.into_command(tenant_id)?;
    let record = state.store.create_factory(cmd).await?;
    Ok((StatusCode::CREATED, Json(record)))
}

async fn create_asset(
    State(state): State<AppState>,
    ApiPath((tenant_id, factory_id)): ApiPath<(Uuid, Uuid)>,
    ApiJson(body): ApiJson<CreateAssetBody>,
) -> Result<(StatusCode, Json<AssetRecord>), HttpError> {
    let cmd = body.into_command(tenant_id, factory_id)?;
    let record = state.store.create_asset(cmd).await?;
    Ok((StatusCode::CREATED, Json(record)))
}

async fn create_ticket(
    State(state): State<AppState>,
    ApiPath((tenant_id, factory_id)): ApiPath<(Uuid, Uuid)>,
    ApiJson(body): ApiJson<CreateTicketBody>,
) -> Result<Response, HttpError> {
    let cmd = body.into_command(tenant_id, factory_id)?;
    let response = state.store.create_ticket(cmd).await?;
    Ok(command_response_to_http(response))
}

async fn transition_ticket(
    State(state): State<AppState>,
    ApiPath((tenant_id, factory_id, ticket_id)): ApiPath<(Uuid, Uuid, Uuid)>,
    ApiJson(body): ApiJson<TransitionBody>,
) -> Result<Response, HttpError> {
    let cmd = body.into_command(tenant_id, factory_id, ticket_id)?;
    let response = state.store.transition_ticket(cmd).await?;
    Ok(command_response_to_http(response))
}

async fn get_ticket(
    State(state): State<AppState>,
    ApiPath((tenant_id, factory_id, ticket_id)): ApiPath<(Uuid, Uuid, Uuid)>,
) -> Result<Json<TicketSnapshot>, HttpError> {
    let snapshot = state
        .store
        .get_ticket(tenant_id, factory_id, ticket_id)
        .await?;
    Ok(Json(snapshot))
}

async fn get_timeline(
    State(state): State<AppState>,
    ApiPath((tenant_id, factory_id, ticket_id)): ApiPath<(Uuid, Uuid, Uuid)>,
) -> Result<Json<TimelineResponse>, HttpError> {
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
                let status = StatusCode::from_u16(error.status)
                    .unwrap_or(StatusCode::TOO_MANY_REQUESTS);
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
        .route("/v1/tenants", post(create_tenant))
        .route("/v1/tenants/{tenant_id}/factories", post(create_factory))
        .route(
            "/v1/tenants/{tenant_id}/factories/{factory_id}/assets",
            post(create_asset),
        )
        .route(
            "/v1/tenants/{tenant_id}/factories/{factory_id}/tickets",
            post(create_ticket),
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
        .layer(middleware::from_fn_with_state(
            state,
            rate_limit_middleware,
        ))
        .layer(middleware::from_fn(log_requests))
}

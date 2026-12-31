//! Actor, bearer-token, and factory-membership persistence for T3 auth.
//!
//! Tokens are random opaque bearer secrets (`fb_` + 64 hex chars from two
//! UUIDv4 values). Only their SHA-256 hex digest is stored; the plaintext is
//! returned once at creation or rotation. Tokens never appear in logs.

use chrono::{DateTime, Utc};
use factoryboy_core::{sha256_hex, ActorRole};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::error::{is_unique_violation, map_sqlx_error, ApiError};

/// Actor API representation (never includes tokens).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ActorRecord {
    /// Stable actor identifier used in the event ledger and timeline.
    pub actor_id: String,
    /// Optional human-readable display name.
    pub display_name: Option<String>,
    /// True when the actor may manage tenants, factories, actors, and memberships.
    pub is_admin: bool,
    /// RFC 3339 UTC creation timestamp.
    pub created_at: String,
}

/// Authenticated principal resolved from a bearer token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthenticatedActor {
    /// Stable actor identifier.
    pub actor_id: String,
    /// True when the actor is a platform administrator.
    pub is_admin: bool,
}

/// Actor creation result: the record plus the one-time plaintext token.
#[derive(Debug, Clone)]
pub struct ActorTokenRecord {
    /// Actor record without token material.
    pub actor: ActorRecord,
    /// Plaintext bearer token; returned once and never stored.
    pub token: String,
}

/// Factory role membership API representation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MembershipRecord {
    /// Actor holding the role.
    pub actor_id: String,
    /// Tenant scope.
    pub tenant_id: String,
    /// Factory scope.
    pub factory_id: String,
    /// Workflow role (`operator_reporter`, `supervisor_technician`, `owner_manager`).
    pub role: String,
    /// RFC 3339 UTC creation timestamp.
    pub created_at: String,
}

#[derive(Debug, Clone, FromRow)]
struct ActorRow {
    actor_id: String,
    display_name: Option<String>,
    is_admin: bool,
    created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow)]
struct AuthRow {
    actor_id: String,
    is_admin: bool,
}

#[derive(Debug, Clone, FromRow)]
struct MembershipRow {
    actor_id: String,
    tenant_id: Uuid,
    factory_id: Uuid,
    role: String,
    created_at: DateTime<Utc>,
}

fn actor_record(row: ActorRow) -> ActorRecord {
    ActorRecord {
        actor_id: row.actor_id,
        display_name: row.display_name,
        is_admin: row.is_admin,
        created_at: crate::timefmt::format_ts(row.created_at),
    }
}

fn membership_record(row: MembershipRow) -> MembershipRecord {
    MembershipRecord {
        actor_id: row.actor_id,
        tenant_id: row.tenant_id.to_string(),
        factory_id: row.factory_id.to_string(),
        role: row.role,
        created_at: crate::timefmt::format_ts(row.created_at),
    }
}

/// Generates a new opaque bearer token (`fb_` + 64 lowercase hex chars).
pub fn generate_token() -> String {
    format!("fb_{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

/// SHA-256 hex digest used as the stored token lookup key.
pub fn hash_token(token: &str) -> String {
    sha256_hex(token.as_bytes())
}

fn parse_db_role(raw: &str) -> Option<ActorRole> {
    match raw {
        "operator_reporter" => Some(ActorRole::OperatorReporter),
        "supervisor_technician" => Some(ActorRole::SupervisorTechnician),
        "owner_manager" => Some(ActorRole::OwnerManager),
        _ => None,
    }
}

/// Creates an actor and returns its first token exactly once.
pub async fn create_actor(
    pg: &PgPool,
    actor_id: &str,
    display_name: Option<&str>,
    is_admin: bool,
) -> Result<ActorTokenRecord, ApiError> {
    let now = Utc::now();
    let token = generate_token();
    let mut tx = pg
        .begin()
        .await
        .map_err(|err| map_sqlx_error("begin create actor transaction", err))?;
    let row = sqlx::query_as::<_, ActorRow>(
        "INSERT INTO actors (actor_id, display_name, is_admin, created_at) VALUES ($1, $2, $3, $4) \
         RETURNING actor_id, display_name, is_admin, created_at",
    )
    .bind(actor_id)
    .bind(display_name)
    .bind(is_admin)
    .bind(now)
    .fetch_one(&mut *tx)
    .await
    .map_err(|err| {
        if is_unique_violation(&err) {
            ApiError::new(
                409,
                "actor_exists",
                "actor_id already exists",
                serde_json::json!({ "actor_id": actor_id }),
            )
        } else {
            map_sqlx_error("insert actor", err)
        }
    })?;
    sqlx::query("INSERT INTO actor_tokens (token_hash, actor_id, created_at) VALUES ($1, $2, $3)")
        .bind(hash_token(&token))
        .bind(actor_id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|err| map_sqlx_error("insert actor token", err))?;
    tx.commit()
        .await
        .map_err(|err| map_sqlx_error("commit create actor", err))?;
    Ok(ActorTokenRecord {
        actor: actor_record(row),
        token,
    })
}

/// Ensures a platform admin actor exists and issues it a fresh token, revoking
/// any previous tokens for that actor. Used only by the bootstrap endpoint.
pub async fn bootstrap_admin(
    pg: &PgPool,
    actor_id: &str,
    display_name: Option<&str>,
) -> Result<ActorTokenRecord, ApiError> {
    let now = Utc::now();
    let token = generate_token();
    let mut tx = pg
        .begin()
        .await
        .map_err(|err| map_sqlx_error("begin bootstrap transaction", err))?;
    sqlx::query(
        "INSERT INTO actors (actor_id, display_name, is_admin, created_at) \
         VALUES ($1, $2, true, $3) \
         ON CONFLICT (actor_id) DO UPDATE SET is_admin = true",
    )
    .bind(actor_id)
    .bind(display_name)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(|err| map_sqlx_error("bootstrap actor", err))?;
    sqlx::query(
        "UPDATE actor_tokens SET revoked_at = $2 WHERE actor_id = $1 AND revoked_at IS NULL",
    )
    .bind(actor_id)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(|err| map_sqlx_error("revoke bootstrap actor tokens", err))?;
    sqlx::query("INSERT INTO actor_tokens (token_hash, actor_id, created_at) VALUES ($1, $2, $3)")
        .bind(hash_token(&token))
        .bind(actor_id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|err| map_sqlx_error("insert bootstrap token", err))?;
    let row = sqlx::query_as::<_, ActorRow>(
        "SELECT actor_id, display_name, is_admin, created_at FROM actors WHERE actor_id = $1",
    )
    .bind(actor_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|err| map_sqlx_error("load bootstrap actor", err))?;
    tx.commit()
        .await
        .map_err(|err| map_sqlx_error("commit bootstrap", err))?;
    Ok(ActorTokenRecord {
        actor: actor_record(row),
        token,
    })
}

/// Revokes all active tokens for an actor and issues one new token.
pub async fn rotate_actor_token(pg: &PgPool, actor_id: &str) -> Result<String, ApiError> {
    let now = Utc::now();
    let token = generate_token();
    let mut tx = pg
        .begin()
        .await
        .map_err(|err| map_sqlx_error("begin rotate token transaction", err))?;
    let exists = sqlx::query_scalar::<_, i32>("SELECT 1 FROM actors WHERE actor_id = $1")
        .bind(actor_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|err| map_sqlx_error("check actor", err))?;
    if exists.is_none() {
        return Err(ApiError::not_found("actor not found"));
    }
    sqlx::query(
        "UPDATE actor_tokens SET revoked_at = $2 WHERE actor_id = $1 AND revoked_at IS NULL",
    )
    .bind(actor_id)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(|err| map_sqlx_error("revoke actor tokens", err))?;
    sqlx::query("INSERT INTO actor_tokens (token_hash, actor_id, created_at) VALUES ($1, $2, $3)")
        .bind(hash_token(&token))
        .bind(actor_id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|err| map_sqlx_error("insert rotated actor token", err))?;
    tx.commit()
        .await
        .map_err(|err| map_sqlx_error("commit rotate token", err))?;
    Ok(token)
}

/// Revokes all active tokens for an actor; returns how many were revoked.
pub async fn revoke_actor_tokens(pg: &PgPool, actor_id: &str) -> Result<u64, ApiError> {
    let now = Utc::now();
    let exists = sqlx::query_scalar::<_, i32>("SELECT 1 FROM actors WHERE actor_id = $1")
        .bind(actor_id)
        .fetch_optional(pg)
        .await
        .map_err(|err| map_sqlx_error("check actor", err))?;
    if exists.is_none() {
        return Err(ApiError::not_found("actor not found"));
    }
    let result = sqlx::query(
        "UPDATE actor_tokens SET revoked_at = $2 WHERE actor_id = $1 AND revoked_at IS NULL",
    )
    .bind(actor_id)
    .bind(now)
    .execute(pg)
    .await
    .map_err(|err| map_sqlx_error("revoke actor tokens", err))?;
    Ok(result.rows_affected())
}

/// Resolves a bearer token to its active actor, or `None` if unknown/revoked.
pub async fn authenticate_bearer_token(
    pg: &PgPool,
    token: &str,
) -> Result<Option<AuthenticatedActor>, ApiError> {
    let row = sqlx::query_as::<_, AuthRow>(
        "SELECT a.actor_id, a.is_admin \
         FROM actor_tokens t JOIN actors a ON a.actor_id = t.actor_id \
         WHERE t.token_hash = $1 AND t.revoked_at IS NULL",
    )
    .bind(hash_token(token))
    .fetch_optional(pg)
    .await
    .map_err(|err| map_sqlx_error("lookup actor token", err))?;
    Ok(row.map(|row| AuthenticatedActor {
        actor_id: row.actor_id,
        is_admin: row.is_admin,
    }))
}

/// Constant-time string comparison for bootstrap secret checks.
pub fn constant_time_eq(left: &str, right: &str) -> bool {
    let left = left.as_bytes();
    let right = right.as_bytes();
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in left.iter().zip(right.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

/// Returns true when the actor is explicitly flagged as an ingest service
/// (allowed to attribute an ODK submission to a different reporter actor).
pub async fn is_ingest_service_actor(pg: &PgPool, actor_id: &str) -> Result<bool, ApiError> {
    let row =
        sqlx::query_scalar::<_, i32>("SELECT 1 FROM ingest_service_actors WHERE actor_id = $1")
            .bind(actor_id)
            .fetch_optional(pg)
            .await
            .map_err(|err| map_sqlx_error("check ingest service actor", err))?;
    Ok(row.is_some())
}

/// Enables or disables the ingest-service flag for an actor; idempotent.
/// Returns 404 `not_found` when the actor does not exist.
pub async fn set_ingest_service_actor(
    pg: &PgPool,
    actor_id: &str,
    enabled: bool,
) -> Result<(), ApiError> {
    let exists = sqlx::query_scalar::<_, i32>("SELECT 1 FROM actors WHERE actor_id = $1")
        .bind(actor_id)
        .fetch_optional(pg)
        .await
        .map_err(|err| map_sqlx_error("check actor", err))?;
    if exists.is_none() {
        return Err(ApiError::not_found("actor not found"));
    }
    if enabled {
        sqlx::query(
            "INSERT INTO ingest_service_actors (actor_id, created_at) VALUES ($1, $2) \
             ON CONFLICT (actor_id) DO NOTHING",
        )
        .bind(actor_id)
        .bind(Utc::now())
        .execute(pg)
        .await
        .map_err(|err| map_sqlx_error("enable ingest service actor", err))?;
    } else {
        sqlx::query("DELETE FROM ingest_service_actors WHERE actor_id = $1")
            .bind(actor_id)
            .execute(pg)
            .await
            .map_err(|err| map_sqlx_error("disable ingest service actor", err))?;
    }
    Ok(())
}

/// Lists all role memberships for an actor.
pub async fn actor_memberships(
    pg: &PgPool,
    actor_id: &str,
) -> Result<Vec<MembershipRecord>, ApiError> {
    let rows = sqlx::query_as::<_, MembershipRow>(
        "SELECT actor_id, tenant_id, factory_id, role, created_at \
         FROM factory_memberships WHERE actor_id = $1 \
         ORDER BY tenant_id, factory_id, role",
    )
    .bind(actor_id)
    .fetch_all(pg)
    .await
    .map_err(|err| map_sqlx_error("list actor memberships", err))?;
    Ok(rows.into_iter().map(membership_record).collect())
}

/// Returns true when the tenant/factory pair exists.
pub async fn factory_exists(
    pg: &PgPool,
    tenant_id: Uuid,
    factory_id: Uuid,
) -> Result<bool, ApiError> {
    let row =
        sqlx::query_scalar::<_, i32>("SELECT 1 FROM factories WHERE tenant_id = $1 AND id = $2")
            .bind(tenant_id)
            .bind(factory_id)
            .fetch_optional(pg)
            .await
            .map_err(|err| map_sqlx_error("check factory scope", err))?;
    Ok(row.is_some())
}

/// Returns the actor's roles in one factory scope.
pub async fn actor_factory_roles(
    pg: &PgPool,
    actor_id: &str,
    tenant_id: Uuid,
    factory_id: Uuid,
) -> Result<Vec<ActorRole>, ApiError> {
    let rows = sqlx::query_scalar::<_, String>(
        "SELECT role FROM factory_memberships \
         WHERE actor_id = $1 AND tenant_id = $2 AND factory_id = $3",
    )
    .bind(actor_id)
    .bind(tenant_id)
    .bind(factory_id)
    .fetch_all(pg)
    .await
    .map_err(|err| map_sqlx_error("list actor factory roles", err))?;
    Ok(rows.iter().filter_map(|raw| parse_db_role(raw)).collect())
}

/// Grants a role to an actor in a factory; idempotent. Returns the record and
/// whether it was newly created.
pub async fn assign_membership(
    pg: &PgPool,
    tenant_id: Uuid,
    factory_id: Uuid,
    actor_id: &str,
    role: ActorRole,
) -> Result<(MembershipRecord, bool), ApiError> {
    let actor_exists = sqlx::query_scalar::<_, i32>("SELECT 1 FROM actors WHERE actor_id = $1")
        .bind(actor_id)
        .fetch_optional(pg)
        .await
        .map_err(|err| map_sqlx_error("check actor", err))?;
    if actor_exists.is_none() {
        return Err(ApiError::not_found("actor not found"));
    }
    let factory_exists =
        sqlx::query_scalar::<_, i32>("SELECT 1 FROM factories WHERE tenant_id = $1 AND id = $2")
            .bind(tenant_id)
            .bind(factory_id)
            .fetch_optional(pg)
            .await
            .map_err(|err| map_sqlx_error("check factory", err))?;
    if factory_exists.is_none() {
        return Err(ApiError::not_found("factory not found"));
    }
    let now = Utc::now();
    let inserted = sqlx::query(
        "INSERT INTO factory_memberships (actor_id, tenant_id, factory_id, role, created_at) \
         VALUES ($1, $2, $3, $4, $5) \
         ON CONFLICT (actor_id, tenant_id, factory_id, role) DO NOTHING",
    )
    .bind(actor_id)
    .bind(tenant_id)
    .bind(factory_id)
    .bind(role.as_str())
    .bind(now)
    .execute(pg)
    .await
    .map_err(|err| map_sqlx_error("insert membership", err))?;
    let row = sqlx::query_as::<_, MembershipRow>(
        "SELECT actor_id, tenant_id, factory_id, role, created_at \
         FROM factory_memberships \
         WHERE actor_id = $1 AND tenant_id = $2 AND factory_id = $3 AND role = $4",
    )
    .bind(actor_id)
    .bind(tenant_id)
    .bind(factory_id)
    .bind(role.as_str())
    .fetch_one(pg)
    .await
    .map_err(|err| map_sqlx_error("load membership", err))?;
    Ok((membership_record(row), inserted.rows_affected() == 1))
}

/// Removes a role from an actor in a factory; returns true if it was removed.
pub async fn remove_membership(
    pg: &PgPool,
    tenant_id: Uuid,
    factory_id: Uuid,
    actor_id: &str,
    role: ActorRole,
) -> Result<bool, ApiError> {
    let result = sqlx::query(
        "DELETE FROM factory_memberships \
         WHERE actor_id = $1 AND tenant_id = $2 AND factory_id = $3 AND role = $4",
    )
    .bind(actor_id)
    .bind(tenant_id)
    .bind(factory_id)
    .bind(role.as_str())
    .execute(pg)
    .await
    .map_err(|err| map_sqlx_error("delete membership", err))?;
    Ok(result.rows_affected() == 1)
}

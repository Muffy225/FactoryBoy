-- FactoryBoy auth model (T3): actors, hashed bearer tokens, and per-factory
-- role memberships. Local synthetic-data prototype; tokens are issued by the
-- admin API and only their SHA-256 hash is stored.

CREATE TABLE actors (
    actor_id text PRIMARY KEY,
    display_name text NULL,
    is_admin boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL
);

CREATE TABLE actor_tokens (
    token_hash text PRIMARY KEY,
    actor_id text NOT NULL REFERENCES actors(actor_id),
    created_at timestamptz NOT NULL,
    revoked_at timestamptz NULL
);

CREATE INDEX idx_actor_tokens_actor ON actor_tokens (actor_id);

CREATE TABLE factory_memberships (
    actor_id text NOT NULL REFERENCES actors(actor_id),
    tenant_id uuid NOT NULL,
    factory_id uuid NOT NULL,
    role text NOT NULL CHECK (role IN ('operator_reporter', 'supervisor_technician', 'owner_manager')),
    created_at timestamptz NOT NULL,
    PRIMARY KEY (actor_id, tenant_id, factory_id, role),
    FOREIGN KEY (tenant_id, factory_id) REFERENCES factories (tenant_id, id)
);

CREATE INDEX idx_factory_memberships_scope ON factory_memberships (tenant_id, factory_id);

-- FactoryBoy engine vertical slice schema (PostgreSQL canonical state).
-- Local synthetic-data prototype only; no production auth or customer data.

CREATE TABLE tenants (
    id uuid PRIMARY KEY,
    name text NOT NULL,
    created_at timestamptz NOT NULL
);

CREATE TABLE factories (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL REFERENCES tenants(id),
    name text NOT NULL,
    timezone text NOT NULL,
    language text NOT NULL,
    currency text NOT NULL DEFAULT 'INR',
    created_at timestamptz NOT NULL,
    UNIQUE (tenant_id, id)
);

CREATE TABLE assets (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    factory_id uuid NOT NULL,
    name text NOT NULL,
    description text NULL,
    line text NOT NULL,
    location text NOT NULL,
    criticality text NOT NULL,
    qr_code text NOT NULL,
    created_at timestamptz NOT NULL,
    UNIQUE (tenant_id, factory_id, qr_code),
    UNIQUE (tenant_id, factory_id, id),
    FOREIGN KEY (tenant_id, factory_id) REFERENCES factories (tenant_id, id)
);

CREATE TABLE tickets (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    factory_id uuid NOT NULL,
    asset_id uuid NOT NULL,
    status text NOT NULL CHECK (status IN ('New', 'Acknowledged', 'Resolved', 'Verified', 'Reopened')),
    cycle_no integer NOT NULL CHECK (cycle_no >= 1),
    version integer NOT NULL CHECK (version >= 1),
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    UNIQUE (tenant_id, factory_id, id),
    FOREIGN KEY (tenant_id, factory_id) REFERENCES factories (tenant_id, id),
    FOREIGN KEY (tenant_id, factory_id, asset_id) REFERENCES assets (tenant_id, factory_id, id)
);

CREATE TABLE ticket_cycles (
    ticket_id uuid NOT NULL,
    cycle_no integer NOT NULL CHECK (cycle_no >= 1),
    tenant_id uuid NOT NULL,
    factory_id uuid NOT NULL,
    opened_at timestamptz NOT NULL,
    acknowledged_at timestamptz NULL,
    resolved_at timestamptz NULL,
    verified_at timestamptz NULL,
    ended_at timestamptz NULL,
    ended_reason text NULL CHECK (ended_reason IN ('still_down', 'failed_verification', 'recurrence')),
    PRIMARY KEY (ticket_id, cycle_no),
    FOREIGN KEY (tenant_id, factory_id, ticket_id) REFERENCES tickets (tenant_id, factory_id, id),
    CHECK ((ended_at IS NULL) = (ended_reason IS NULL))
);

CREATE TABLE event_ledger (
    event_id text PRIMARY KEY,
    tenant_id uuid NOT NULL,
    factory_id uuid NOT NULL,
    ticket_id uuid NOT NULL,
    cycle_no integer NOT NULL,
    event_type text NOT NULL CHECK (event_type IN ('ticket.created', 'ticket.acknowledged', 'ticket.resolved', 'ticket.verified', 'ticket.still_down', 'ticket.reopened')),
    actor_id text NOT NULL,
    actor_role text NOT NULL CHECK (actor_role IN ('operator_reporter', 'supervisor_technician', 'owner_manager')),
    occurred_at timestamptz NOT NULL,
    received_at timestamptz NOT NULL,
    source_submission_id text NULL,
    source_form_version text NULL,
    reason text NULL CHECK (reason IS NULL OR reason IN ('still_down', 'failed_verification', 'recurrence')),
    schema_version integer NOT NULL DEFAULT 1,
    payload_digest text NOT NULL,
    outcome text NOT NULL CHECK (outcome IN ('applied', 'rejected')),
    error_code text NULL CHECK (error_code IS NULL OR error_code IN ('stale_ticket_state', 'invalid_transition', 'role_not_allowed')),
    result jsonb NOT NULL,
    CHECK ((outcome = 'applied' AND error_code IS NULL) OR (outcome = 'rejected' AND error_code IS NOT NULL)),
    FOREIGN KEY (tenant_id, factory_id, ticket_id) REFERENCES tickets (tenant_id, factory_id, id),
    CONSTRAINT event_ledger_cycle_fk
        FOREIGN KEY (ticket_id, cycle_no) REFERENCES ticket_cycles (ticket_id, cycle_no)
);

-- The event ledger is append-only: INSERT is allowed, UPDATE/DELETE/TRUNCATE fail.
CREATE FUNCTION event_ledger_append_only() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'event_ledger is append-only; % is not allowed', TG_OP
        USING ERRCODE = '55000';
END;
$$;

CREATE TRIGGER event_ledger_no_update_delete
    BEFORE UPDATE OR DELETE ON event_ledger
    FOR EACH ROW EXECUTE FUNCTION event_ledger_append_only();

CREATE TRIGGER event_ledger_no_truncate
    BEFORE TRUNCATE ON event_ledger
    FOR EACH STATEMENT EXECUTE FUNCTION event_ledger_append_only();

CREATE TABLE projection_outbox (
    event_id text PRIMARY KEY REFERENCES event_ledger(event_id),
    payload jsonb NOT NULL,
    created_at timestamptz NOT NULL,
    attempts integer NOT NULL DEFAULT 0,
    last_error text NULL,
    processed_at timestamptz NULL
);

CREATE INDEX idx_event_ledger_scope ON event_ledger (tenant_id, factory_id, ticket_id);
CREATE INDEX idx_projection_outbox_pending ON projection_outbox (created_at) WHERE processed_at IS NULL;
CREATE INDEX idx_ticket_cycles_ticket ON ticket_cycles (ticket_id);

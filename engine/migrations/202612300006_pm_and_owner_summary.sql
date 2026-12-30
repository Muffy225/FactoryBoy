-- Engine-owned PM register and assembled owner-summary delivery
-- (ADR 0004, pilot-only amendment of ADR 0002/0003). The PM register holds
-- manually scheduled checklist items; no recurrence, work orders, or
-- compliance certification. Owner-summary schedules configure the agreed
-- cadence, and owner_summary_deliveries stores durable assembled summary
-- snapshots for the pilot (outbound dispatch is not built). Local
-- synthetic-data prototype only.

CREATE TABLE pm_items (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    factory_id uuid NOT NULL,
    asset_id uuid NOT NULL,
    description text NOT NULL
        CHECK (char_length(description) BETWEEN 1 AND 200),
    due_date date NOT NULL,
    status text NOT NULL DEFAULT 'not_done'
        CHECK (status IN ('not_done', 'done')),
    completed_on date NULL,
    completed_by text NULL
        CHECK (completed_by IS NULL OR char_length(completed_by) BETWEEN 1 AND 200),
    note text NOT NULL DEFAULT ''
        CHECK (char_length(note) <= 500),
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    FOREIGN KEY (tenant_id, factory_id, asset_id)
        REFERENCES assets (tenant_id, factory_id, id),
    CONSTRAINT pm_items_completion_check CHECK (
        (status = 'not_done' AND completed_on IS NULL AND completed_by IS NULL)
        OR (status = 'done' AND completed_on IS NOT NULL AND completed_by IS NOT NULL)
    ),
    CONSTRAINT pm_items_updated_after_created CHECK (updated_at >= created_at)
);

CREATE INDEX idx_pm_items_scope_created
    ON pm_items (tenant_id, factory_id, created_at DESC, id DESC);

CREATE INDEX idx_pm_items_scope_due
    ON pm_items (tenant_id, factory_id, due_date, status);

CREATE TABLE owner_summary_schedules (
    tenant_id uuid NOT NULL,
    factory_id uuid NOT NULL,
    cadence_days integer NOT NULL CHECK (cadence_days BETWEEN 1 AND 90),
    lookback_days integer NOT NULL CHECK (lookback_days BETWEEN 1 AND 3650),
    enabled boolean NOT NULL DEFAULT true,
    last_generated_at timestamptz NULL,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    PRIMARY KEY (tenant_id, factory_id),
    FOREIGN KEY (tenant_id, factory_id) REFERENCES factories (tenant_id, id),
    CONSTRAINT owner_summary_schedules_updated_after_created CHECK (updated_at >= created_at)
);

CREATE INDEX idx_owner_summary_schedules_due
    ON owner_summary_schedules (last_generated_at, tenant_id, factory_id)
    WHERE enabled;

CREATE TABLE owner_summary_deliveries (
    delivery_id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    factory_id uuid NOT NULL,
    generated_at timestamptz NOT NULL,
    as_of timestamptz NOT NULL,
    window_from timestamptz NOT NULL,
    lookback_days integer NOT NULL CHECK (lookback_days BETWEEN 1 AND 3650),
    summary jsonb NOT NULL,
    FOREIGN KEY (tenant_id, factory_id) REFERENCES factories (tenant_id, id),
    CONSTRAINT owner_summary_deliveries_window_check CHECK (window_from <= as_of)
);

CREATE INDEX idx_owner_summary_deliveries_scope
    ON owner_summary_deliveries (tenant_id, factory_id, generated_at DESC, delivery_id DESC);

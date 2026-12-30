-- Engine-owned notification and escalation configuration (pilot decision
-- 2026-12-30; see docs/decisions/0003-pilot-decisions.md). Recipients,
-- the escalation threshold, business hours, and holidays live in
-- PostgreSQL and are managed through the admin API. Baserow remains the
-- operational UI for non-engine registers (for example the PM register)
-- and may take over this configuration after the pilot. Dispatch
-- execution, escalation evaluation, and WhatsApp delivery remain To
-- verify and are not built in this migration.

CREATE TABLE notification_recipients (
    recipient_id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    factory_id uuid NOT NULL,
    -- `escalation` recipients receive the one escalation rule's notices.
    purpose text NOT NULL CHECK (purpose IN ('ticket.new', 'ticket.reopened', 'escalation')),
    -- The pilot delivers outbound notifications on WhatsApp only.
    channel text NOT NULL DEFAULT 'whatsapp' CHECK (channel IN ('whatsapp')),
    -- E.164 phone number in production; synthetic values in local runs.
    destination text NOT NULL CHECK (char_length(destination) BETWEEN 1 AND 200),
    display_name text NOT NULL DEFAULT '' CHECK (char_length(display_name) <= 200),
    is_active boolean NOT NULL DEFAULT true,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    FOREIGN KEY (tenant_id, factory_id) REFERENCES factories (tenant_id, id),
    CHECK (updated_at >= created_at)
);

-- One row per (factory, purpose, destination); deleting and re-adding a
-- destination is allowed, but two rows for the same triple cannot exist.
CREATE UNIQUE INDEX notification_recipients_uidx
    ON notification_recipients (tenant_id, factory_id, purpose, destination);

-- Recipient resolution during ticket enqueue scans active rows only.
CREATE INDEX idx_notification_recipients_active
    ON notification_recipients (tenant_id, factory_id, purpose) WHERE is_active;

-- One escalation rule per factory: notify the configured escalation
-- recipients once per cycle when acknowledgement is late. Evaluation is
-- not built yet; the threshold is recorded at onboarding time.
CREATE TABLE escalation_settings (
    tenant_id uuid NOT NULL,
    factory_id uuid NOT NULL,
    -- Minutes an unacknowledged cycle may stay open before escalation.
    threshold_minutes integer NOT NULL CHECK (threshold_minutes BETWEEN 1 AND 10080),
    -- Allows the pilot factory to pause the single escalation rule.
    enabled boolean NOT NULL DEFAULT true,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    PRIMARY KEY (tenant_id, factory_id),
    FOREIGN KEY (tenant_id, factory_id) REFERENCES factories (tenant_id, id),
    CHECK (updated_at >= created_at)
);

-- Local-time business-hour windows used by escalation evaluation.
-- ISO day 1 (Monday) .. 7 (Sunday); minutes from local midnight; each
-- window covers [start_minute, end_minute) within one local day (no
-- overnight windows in the pilot). With no rows configured, the
-- escalation rule never fires.
CREATE TABLE business_hours (
    tenant_id uuid NOT NULL,
    factory_id uuid NOT NULL,
    day_of_week smallint NOT NULL CHECK (day_of_week BETWEEN 1 AND 7),
    start_minute smallint NOT NULL CHECK (start_minute BETWEEN 0 AND 1439),
    end_minute smallint NOT NULL CHECK (end_minute BETWEEN 1 AND 1440),
    CHECK (end_minute > start_minute),
    created_at timestamptz NOT NULL,
    PRIMARY KEY (tenant_id, factory_id, day_of_week),
    FOREIGN KEY (tenant_id, factory_id) REFERENCES factories (tenant_id, id)
);

-- Factory-local holidays that suppress escalation evaluation for that
-- local day. Dates are stored as plain local dates (no timezone).
CREATE TABLE factory_holidays (
    tenant_id uuid NOT NULL,
    factory_id uuid NOT NULL,
    holiday_date date NOT NULL,
    note text NOT NULL DEFAULT '' CHECK (char_length(note) <= 200),
    created_at timestamptz NOT NULL,
    PRIMARY KEY (tenant_id, factory_id, holiday_date),
    FOREIGN KEY (tenant_id, factory_id) REFERENCES factories (tenant_id, id)
);

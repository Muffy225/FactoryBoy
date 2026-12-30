-- Notification outbox foundation (local synthetic-data prototype).
--
-- One row per (event_id, purpose, recipient) is written in the same
-- PostgreSQL transaction as the ticket change. Dispatch (n8n/WhatsApp),
-- recipient configuration, retry execution, and escalation evaluation
-- remain To verify and are not built.

CREATE TABLE notification_outbox (
    outbox_id uuid PRIMARY KEY,
    event_id text NOT NULL REFERENCES event_ledger(event_id),
    purpose text NOT NULL CHECK (purpose IN ('ticket.new', 'ticket.reopened')),
    tenant_id uuid NOT NULL,
    factory_id uuid NOT NULL,
    ticket_id uuid NOT NULL,
    cycle_no integer NOT NULL CHECK (cycle_no >= 1),
    -- Empty string means the recipient is not resolved yet; recipient
    -- configuration is Baserow-owned and To verify.
    recipient text NOT NULL DEFAULT '',
    state text NOT NULL DEFAULT 'pending'
        CHECK (state IN ('pending', 'claimed', 'sent', 'retry_scheduled', 'failed_permanent', 'blocked')),
    attempt_count integer NOT NULL DEFAULT 0 CHECK (attempt_count >= 0),
    next_attempt_at timestamptz NULL,
    last_error text NULL,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    FOREIGN KEY (tenant_id, factory_id, ticket_id) REFERENCES tickets (tenant_id, factory_id, id),
    CONSTRAINT notification_outbox_cycle_fk
        FOREIGN KEY (ticket_id, cycle_no) REFERENCES ticket_cycles (ticket_id, cycle_no),
    CHECK (updated_at >= created_at)
);

CREATE UNIQUE INDEX notification_outbox_dedupe_uidx
    ON notification_outbox (event_id, purpose, recipient);

CREATE INDEX idx_notification_outbox_scope_created
    ON notification_outbox (tenant_id, factory_id, created_at DESC, outbox_id DESC);

CREATE INDEX idx_notification_outbox_state
    ON notification_outbox (state, next_attempt_at);

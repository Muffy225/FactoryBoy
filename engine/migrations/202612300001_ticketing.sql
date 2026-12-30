-- Ticketing read and integrity hardening (local synthetic-data prototype).
--
-- 1) Event-time ordering constraints: cycle timestamps must be monotonic.
-- 2) One creation event per source submission within a factory.
-- 3) Indexes for the keyset-paginated ticket list.

ALTER TABLE tickets
    ADD CONSTRAINT tickets_updated_after_created
    CHECK (updated_at >= created_at);

ALTER TABLE ticket_cycles
    ADD CONSTRAINT ticket_cycles_ack_after_open
    CHECK (acknowledged_at IS NULL OR acknowledged_at >= opened_at);

ALTER TABLE ticket_cycles
    ADD CONSTRAINT ticket_cycles_resolve_after_ack
    CHECK (resolved_at IS NULL OR (acknowledged_at IS NOT NULL AND resolved_at >= acknowledged_at));

ALTER TABLE ticket_cycles
    ADD CONSTRAINT ticket_cycles_verify_after_resolve
    CHECK (verified_at IS NULL OR (resolved_at IS NOT NULL AND verified_at >= resolved_at));

ALTER TABLE ticket_cycles
    ADD CONSTRAINT ticket_cycles_ended_after_latest
    CHECK (ended_at IS NULL OR ended_at >= COALESCE(verified_at, resolved_at, acknowledged_at, opened_at));

CREATE UNIQUE INDEX event_ledger_creation_source_uidx
    ON event_ledger (tenant_id, factory_id, source_submission_id)
    WHERE event_type = 'ticket.created' AND source_submission_id IS NOT NULL;

CREATE INDEX idx_tickets_factory_created
    ON tickets (tenant_id, factory_id, created_at DESC, id DESC);

CREATE INDEX idx_tickets_factory_status_created
    ON tickets (tenant_id, factory_id, status, created_at DESC, id DESC);

CREATE INDEX idx_tickets_factory_asset_created
    ON tickets (tenant_id, factory_id, asset_id, created_at DESC, id DESC);

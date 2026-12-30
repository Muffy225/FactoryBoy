-- Escalation scheduler support (ADR 0003 decision 3).
--
-- The engine-internal scheduler evaluates the single escalation rule
-- (unacknowledged current cycle past the factory threshold during
-- configured business hours in the factory timezone, excluding holidays)
-- and enqueues escalation notifications once per ticket cycle. The
-- escalation event is an internal orchestration event, not a ticket
-- lifecycle ledger row; escalation_firings holds it and its
-- (ticket_id, cycle_no) uniqueness is the once-per-cycle guarantee.

CREATE TABLE escalation_firings (
    escalation_event_id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    factory_id uuid NOT NULL,
    ticket_id uuid NOT NULL,
    cycle_no integer NOT NULL CHECK (cycle_no >= 1),
    fired_at timestamptz NOT NULL,
    UNIQUE (ticket_id, cycle_no),
    FOREIGN KEY (tenant_id, factory_id, ticket_id) REFERENCES tickets (tenant_id, factory_id, id),
    CONSTRAINT escalation_firings_cycle_fk
        FOREIGN KEY (ticket_id, cycle_no) REFERENCES ticket_cycles (ticket_id, cycle_no)
);

CREATE INDEX idx_escalation_firings_scope
    ON escalation_firings (tenant_id, factory_id, fired_at DESC);

-- The outbox now also carries escalation rows. Lifecycle notification
-- rows keep their required event_ledger reference; escalation rows carry
-- a required escalation_firings reference and no ledger event.
ALTER TABLE notification_outbox
    DROP CONSTRAINT notification_outbox_event_id_fkey;
ALTER TABLE notification_outbox
    ALTER COLUMN event_id DROP NOT NULL;
ALTER TABLE notification_outbox
    ADD CONSTRAINT notification_outbox_event_id_fkey
    FOREIGN KEY (event_id) REFERENCES event_ledger(event_id);

ALTER TABLE notification_outbox
    DROP CONSTRAINT notification_outbox_purpose_check;
ALTER TABLE notification_outbox
    ADD CONSTRAINT notification_outbox_purpose_check
    CHECK (purpose IN ('ticket.new', 'ticket.reopened', 'escalation'));

ALTER TABLE notification_outbox
    ADD COLUMN escalation_event_id uuid NULL
    REFERENCES escalation_firings(escalation_event_id);

ALTER TABLE notification_outbox
    ADD CONSTRAINT notification_outbox_source_check CHECK (
        (purpose = 'escalation' AND event_id IS NULL AND escalation_event_id IS NOT NULL)
        OR (purpose <> 'escalation' AND event_id IS NOT NULL AND escalation_event_id IS NULL)
    );

-- The lifecycle dedupe index (event_id, purpose, recipient) does not cover
-- escalation rows because event_id is null there; this partial unique index
-- keeps one escalation outbox row per firing and recipient (an empty
-- recipient string represents the unaddressed row when no escalation
-- recipient is configured).
CREATE UNIQUE INDEX notification_outbox_escalation_uidx
    ON notification_outbox (escalation_event_id, recipient)
    WHERE purpose = 'escalation';

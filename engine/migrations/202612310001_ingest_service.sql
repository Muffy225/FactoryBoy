-- Reporter attribution for ODK ingestion: actors explicitly flagged as
-- ingest services may attribute a forwarded ticket to a different reporter
-- actor holding operator_reporter in the factory. Local synthetic-data
-- prototype only.

CREATE TABLE ingest_service_actors (
    actor_id text PRIMARY KEY REFERENCES actors(actor_id),
    created_at timestamptz NOT NULL
);

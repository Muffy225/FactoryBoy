//! MongoDB timeline projection adapter.
//!
//! The `ticket_events` collection is a rebuildable read model keyed by
//! `_id = event_id`. It is never used for transitions or idempotency.

use std::time::Duration;

use mongodb::bson::{doc, Bson, Document};
use mongodb::options::ClientOptions;
use mongodb::{Client, Collection, IndexModel};
use uuid::Uuid;

use crate::models::{OutboxEvent, TimelineEvent};
use crate::timefmt::{format_millis, parse_ts};

/// 1-second Mongo readiness probe timeout.
const MONGO_PING_TIMEOUT: Duration = Duration::from_secs(1);

/// MongoDB client wrapper bound to one database.
#[derive(Clone)]
pub struct MongoStore {
    client: Client,
    database: String,
}

impl MongoStore {
    /// Parses options and builds a lazy client with bounded selection timeouts.
    /// No connection is attempted here; MongoDB may be down at startup.
    pub async fn connect(uri: &str, database: &str) -> Result<Self, mongodb::error::Error> {
        let mut options = ClientOptions::parse(uri).await?;
        options.server_selection_timeout = Some(Duration::from_secs(2));
        options.connect_timeout = Some(Duration::from_secs(2));
        options.app_name = Some("factoryboy-api".to_string());
        let client = Client::with_options(options)?;
        Ok(Self {
            client,
            database: database.to_string(),
        })
    }

    fn collection(&self) -> Collection<Document> {
        self.client
            .database(&self.database)
            .collection::<Document>("ticket_events")
    }

    /// 1-second readiness probe (`ping` command on admin database).
    pub async fn ping(&self) -> bool {
        let admin = self.client.database("admin");
        let command = doc! { "ping": 1 };
        let fut = admin.run_command(command);
        matches!(
            tokio::time::timeout(MONGO_PING_TIMEOUT, fut).await,
            Ok(Ok(_))
        )
    }

    /// Creates the timeline lookup index; idempotent and safe to retry.
    pub async fn ensure_index(&self) -> Result<(), String> {
        let keys = doc! {
            "tenant_id": 1,
            "factory_id": 1,
            "ticket_id": 1,
            "occurred_at": 1
        };
        let index = IndexModel::builder().keys(keys).build();
        self.collection()
            .create_index(index)
            .await
            .map(|_| ())
            .map_err(|err| format!("mongo create_index failed: {err}"))
    }

    /// Idempotently upserts one applied outbox event using `$setOnInsert`.
    pub async fn upsert_timeline_event(&self, event: &OutboxEvent) -> Result<(), String> {
        let occurred_at = parse_ts(&event.occurred_at)
            .ok_or_else(|| "invalid occurred_at in outbox payload".to_string())?;
        let recorded_at = parse_ts(&event.recorded_at)
            .ok_or_else(|| "invalid recorded_at in outbox payload".to_string())?;

        let mut doc = Document::new();
        doc.insert("_id", event.event_id.clone());
        doc.insert("event_id", event.event_id.clone());
        doc.insert("tenant_id", event.tenant_id.clone());
        doc.insert("factory_id", event.factory_id.clone());
        doc.insert("ticket_id", event.ticket_id.clone());
        doc.insert("cycle_no", event.cycle_no);
        doc.insert("event_type", event.event_type.clone());
        doc.insert("actor_id", event.actor_id.clone());
        doc.insert("actor_role", event.actor_role.clone());
        doc.insert(
            "occurred_at",
            Bson::DateTime(mongodb::bson::DateTime::from_millis(
                occurred_at.timestamp_millis(),
            )),
        );
        doc.insert(
            "recorded_at",
            Bson::DateTime(mongodb::bson::DateTime::from_millis(
                recorded_at.timestamp_millis(),
            )),
        );
        doc.insert("reason", opt_string_bson(&event.reason));
        doc.insert(
            "source_submission_id",
            opt_string_bson(&event.source_submission_id),
        );
        doc.insert(
            "source_form_version",
            opt_string_bson(&event.source_form_version),
        );
        doc.insert("schema_version", event.schema_version);
        doc.insert("derived", true);

        let filter = doc! { "_id": event.event_id.clone() };
        let update = doc! { "$setOnInsert": doc };
        self.collection()
            .update_one(filter, update)
            .upsert(true)
            .await
            .map(|_| ())
            .map_err(|err| format!("mongo upsert failed: {err}"))
    }

    /// Reads derived timeline events for a scoped ticket ordered by
    /// `occurred_at` then `_id` ascending.
    pub async fn get_timeline(
        &self,
        tenant_id: Uuid,
        factory_id: Uuid,
        ticket_id: Uuid,
    ) -> Result<Vec<TimelineEvent>, String> {
        let filter = doc! {
            "tenant_id": tenant_id.to_string(),
            "factory_id": factory_id.to_string(),
            "ticket_id": ticket_id.to_string()
        };
        let mut cursor = self
            .collection()
            .find(filter)
            .sort(doc! { "occurred_at": 1, "_id": 1 })
            .await
            .map_err(|err| format!("mongo find failed: {err}"))?;

        let mut events = Vec::new();
        while cursor
            .advance()
            .await
            .map_err(|err| format!("mongo cursor failed: {err}"))?
        {
            let doc: Document = cursor
                .deserialize_current()
                .map_err(|err| format!("mongo decode failed: {err}"))?;
            events.push(timeline_event_from_doc(&doc)?);
        }
        Ok(events)
    }
}

fn opt_string_bson(value: &Option<String>) -> Bson {
    match value {
        Some(text) => Bson::String(text.clone()),
        None => Bson::Null,
    }
}

fn get_required_string(doc: &Document, key: &str) -> Result<String, String> {
    doc.get_str(key)
        .map(|value| value.to_string())
        .map_err(|err| format!("mongo document missing string {key}: {err}"))
}

fn get_optional_string(doc: &Document, key: &str) -> Result<Option<String>, String> {
    match doc.get(key) {
        None | Some(Bson::Null) => Ok(None),
        Some(Bson::String(text)) => Ok(Some(text.clone())),
        Some(other) => Err(format!("mongo document has invalid {key}: {other:?}")),
    }
}

fn get_datetime_string(doc: &Document, key: &str) -> Result<String, String> {
    let value = doc
        .get_datetime(key)
        .map_err(|err| format!("mongo document missing date {key}: {err}"))?;
    let millis = value.timestamp_millis();
    format_millis(millis).ok_or_else(|| format!("mongo document has out-of-range {key}"))
}

fn get_i32_field(doc: &Document, key: &str) -> Result<i32, String> {
    doc.get_i32(key)
        .map_err(|err| format!("mongo document missing integer {key}: {err}"))
}

fn timeline_event_from_doc(doc: &Document) -> Result<TimelineEvent, String> {
    let event_id = match doc.get("_id") {
        Some(Bson::String(value)) => value.clone(),
        _ => get_required_string(doc, "event_id")?,
    };
    Ok(TimelineEvent {
        event_id,
        tenant_id: get_required_string(doc, "tenant_id")?,
        factory_id: get_required_string(doc, "factory_id")?,
        ticket_id: get_required_string(doc, "ticket_id")?,
        cycle_no: get_i32_field(doc, "cycle_no")?,
        event_type: get_required_string(doc, "event_type")?,
        actor_id: get_required_string(doc, "actor_id")?,
        actor_role: get_required_string(doc, "actor_role")?,
        occurred_at: get_datetime_string(doc, "occurred_at")?,
        recorded_at: get_datetime_string(doc, "recorded_at")?,
        reason: get_optional_string(doc, "reason")?,
        source_submission_id: get_optional_string(doc, "source_submission_id")?,
        source_form_version: get_optional_string(doc, "source_form_version")?,
        schema_version: get_i32_field(doc, "schema_version")?,
        derived: true,
    })
}


//! Read exactly one Home Backup catalog from the caller's authorized database.
use crate::catalog_export_authority;
use crate::catalog_export_command::{Result, CATALOG_COLLECTIONS};
use crate::catalog_export_command_rules::catalog_identity;
use crate::catalog_snapshot_rules::{
    catalog_snapshot_collection, catalog_snapshot_cursor, catalog_snapshot_cursor_item,
    catalog_snapshot_cut, catalog_snapshot_defaults, catalog_snapshot_index,
    catalog_snapshot_initial, catalog_snapshot_page_charge, catalog_snapshot_page_size,
    catalog_snapshot_row_charge, catalog_snapshot_row_id, catalog_snapshot_same_scope,
    catalog_snapshot_schema_reply, catalog_snapshot_size, CatalogSnapshotBudget,
};
use crate::catalog_snapshot_wire_rules::{
    catalog_snapshot_collection_fields, catalog_snapshot_envelope, catalog_snapshot_identity,
    catalog_snapshot_payload, catalog_snapshot_stamp, CatalogJsonField,
};
use mongodb::{
    bson::{doc, Bson, Document},
    options::{Collation, CollectionOptions, Hint, ReadConcern},
    Client, ClientSession, Database,
};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, time::Duration};

#[derive(Clone, Copy)]
pub struct CatalogSnapshotLimits {
    pub page_size: u32,
    pub pages: usize,
    pub rows: usize,
    pub source_bytes: usize,
    pub output_bytes: usize,
    pub timeout: Duration,
}

impl Default for CatalogSnapshotLimits {
    // formal: core — Carry the original budget and timeout values into the snapshot limits. | catalog_snapshot_rules::catalog_snapshot_defaults
    fn default() -> Self {
        let original = catalog_snapshot_defaults();
        Self {
            page_size: original.page_size,
            pages: original.pages,
            rows: original.rows,
            source_bytes: original.source_bytes,
            output_bytes: original.output_bytes,
            timeout: Duration::from_secs(original.timeout_seconds),
        }
    }
}

#[derive(Clone)]
pub struct CatalogSnapshotIdentity {
    pub source_revision_claim: String,
    pub executable_sha256: String,
}

/// The existing application owns the prepared schema, strict codecs and the wall clock.
#[async_trait::async_trait]
pub trait CatalogSnapshotBackend: Sync {
    async fn schema_preparation(&self, database: &Database) -> Option<()>;
    async fn sandbox_index_presence(&self, database: &Database) -> Option<bool>;
    fn collection_entries(&self, reply: &Document) -> Option<Vec<Document>>;
    fn project(&self, collection: &str, row: Document) -> Result<Value>;
    fn observed_at(&self) -> String;
}

/// A test may observe a completed page before the snapshot continues.
#[async_trait::async_trait]
pub trait PageHook: Send + Sync {
    // formal: blocked — The async-trait default returns success for the original collection and page without adding an effect. | catalog_snapshot_boundary::default_page_observer_completes_without_an_effect
    async fn after_page(&self, _collection: &str, _page: usize) -> Result<()> {
        Ok(())
    }
}

#[async_trait::async_trait]
impl PageHook for () {}

struct Budget {
    pages: usize,
    charged: CatalogSnapshotBudget,
}

// formal: core — Admit the actual export identity and page size before the read-only MongoDB sequence. Scope recheck and the original wire layouts precede the final size admission. | catalog_snapshot_rules::catalog_snapshot_page_size
pub async fn observe(
    backend: &impl CatalogSnapshotBackend,
    client: &Client,
    database: &Database,
    identity: CatalogSnapshotIdentity,
    limits: CatalogSnapshotLimits,
    hook: Option<&dyn PageHook>,
) -> Result<Vec<u8>> {
    catalog_identity(
        identity.source_revision_claim.as_bytes(),
        identity.executable_sha256.as_bytes(),
    )?;
    let page_size = catalog_snapshot_page_size(limits.page_size)?;
    let cursor_plan = catalog_snapshot_cursor();
    tokio::time::timeout(limits.timeout, async {
        catalog_export_authority::verify(database, &CATALOG_COLLECTIONS).await?;
        catalog_snapshot_schema_reply(backend.schema_preparation(database).await)?;
        catalog_snapshot_index(backend.sandbox_index_presence(database).await)?;
        let scope_sha256 = scope_identity(backend, database).await?;
        let started = backend.observed_at();
        let mut session = client
            .start_session()
            .snapshot(cursor_plan.snapshot_session)
            .await
            .map_err(|_| "catalog_export_snapshot_unavailable")?;
        let mut collections = BTreeMap::new();
        let initial = catalog_snapshot_initial();
        let mut budget = Budget {
            pages: initial.pages,
            charged: initial.charges,
        };
        for collection in CATALOG_COLLECTIONS {
            let rows = enumerate(
                backend,
                database,
                collection,
                &mut session,
                limits,
                &mut budget,
                hook,
            )
            .await?;
            collections.insert(collection, rows);
        }
        let cut = catalog_snapshot_cut(session.snapshot_time())?;
        catalog_snapshot_schema_reply(backend.schema_preparation(database).await)?;
        catalog_snapshot_same_scope(&scope_sha256, &scope_identity(backend, database).await?)?;
        let session_bytes = mongodb::bson::serialize_to_vec(session.id())
            .map_err(|_| "catalog_export_snapshot_unavailable")?;
        let digest = |bytes: &[u8]| format!("{:x}", Sha256::digest(bytes));
        let json_field = |(key, field): (&str, CatalogJsonField<Value>)| {
            (
                key.to_owned(),
                match field {
                    CatalogJsonField::Literal(value) => Value::String(value.into()),
                    CatalogJsonField::Observed(value) => value,
                },
            )
        };
        let identity = Value::Object(Map::from_iter(
            catalog_snapshot_identity(
                json!(identity.source_revision_claim),
                json!(identity.executable_sha256),
            )
            .map(json_field),
        ));
        let run_id = uuid::Uuid::new_v4().to_string();
        let finished = backend.observed_at();
        let snapshot = Value::Object(Map::from_iter(
            catalog_snapshot_stamp(
                json!(cut.time),
                json!(cut.increment),
                json!(digest(&session_bytes)),
                json!(scope_sha256),
            )
            .map(json_field),
        ));
        let payload = Value::Object(Map::from_iter(
            catalog_snapshot_payload(
                json!(run_id),
                identity,
                json!(started),
                json!(finished),
                snapshot,
                json!(page_size),
                json!(collections),
            )
            .map(json_field),
        ));
        let payload_json =
            serde_json::to_string(&payload).map_err(|_| "catalog_export_encoding_failed")?;
        let envelope = Value::Object(Map::from_iter(
            catalog_snapshot_envelope(json!(digest(payload_json.as_bytes())), json!(payload_json))
                .map(json_field),
        ));
        let bytes = serde_json::to_vec(&envelope).map_err(|_| "catalog_export_encoding_failed")?;
        catalog_snapshot_size(bytes.len(), limits.output_bytes)?;
        Ok(bytes)
    })
    .await
    .map_err(|_| "catalog_export_timeout")?
}

// formal: core — Use the actual MongoDB metadata row and binary UUID in the collection identity check, then hash the original BSON framing. | catalog_snapshot_rules::catalog_snapshot_collection
async fn scope_identity(
    backend: &impl CatalogSnapshotBackend,
    database: &Database,
) -> Result<String> {
    let plan = catalog_snapshot_cursor();
    let mut identity = Sha256::new();
    identity.update(database.name().as_bytes());
    for collection in CATALOG_COLLECTIONS {
        let reply = database
            .run_command(doc! {"listCollections": 1, "filter": {"name": collection},
            "cursor": {"batchSize": plan.metadata_batch}, "maxTimeMS": plan.metadata_milliseconds})
            .await
            .map_err(|_| "catalog_export_schema_unprepared")?;
        let rows = catalog_snapshot_schema_reply(backend.collection_entries(&reply))?;
        let first = rows.first();
        let name = first.and_then(|row| row.get_str("name").ok());
        let kind = first.and_then(|row| row.get_str("type").ok());
        let uuid = first
            .and_then(|row| row.get_document("info").ok())
            .and_then(|info| info.get("uuid"))
            .filter(|uuid| matches!(uuid, Bson::Binary(_)));
        let uuid = catalog_snapshot_collection(collection, rows.len(), name, kind, uuid)?;
        identity.update(
            mongodb::bson::serialize_to_vec(&doc! {"name": collection, "uuid": uuid.clone()})
                .map_err(|_| "catalog_export_schema_unprepared")?,
        );
    }
    Ok(format!("{:x}", identity.finalize()))
}

// formal: core — On the same MongoDB session, charge each page and pass actual row identities and encoded byte sizes to the snapshot rules. | catalog_snapshot_rules::catalog_snapshot_page_charge
async fn enumerate(
    backend: &impl CatalogSnapshotBackend,
    database: &Database,
    name: &str,
    session: &mut ClientSession,
    limits: CatalogSnapshotLimits,
    budget: &mut Budget,
    hook: Option<&dyn PageHook>,
) -> Result<Value> {
    let collection = database.collection_with_options::<Document>(
        name,
        CollectionOptions::builder()
            .read_concern(ReadConcern::snapshot())
            .build(),
    );
    let mut rows = Vec::new();
    let initial = catalog_snapshot_initial();
    let mut pages = initial.pages;
    let mut last = initial.predecessor.map(str::to_owned);
    let plan = catalog_snapshot_cursor();
    let mut sort = Document::new();
    sort.insert(plan.key, plan.direction);
    let mut cursor = collection
        .find(doc! {})
        .sort(sort)
        .collation(Collation::builder().locale(plan.locale).build())
        .hint(Hint::Name(plan.hint.into()))
        .batch_size(limits.page_size)
        .max_time(Duration::from_secs(plan.cursor_seconds))
        .session(&mut *session)
        .await
        .map_err(|_| "catalog_export_read_failed")?;
    let charges = CatalogSnapshotBudget {
        rows: limits.rows,
        source_bytes: limits.source_bytes,
        output_bytes: limits.output_bytes,
    };
    loop {
        (budget.pages, pages) = catalog_snapshot_page_charge(budget.pages, pages, limits.pages)?;
        let mut eof = false;
        for _ in 0..limits.page_size {
            let Some(row) = catalog_snapshot_cursor_item(cursor.next(&mut *session).await)? else {
                eof = true;
                break;
            };
            let id = catalog_snapshot_row_id(last.as_deref(), row.get_str(plan.key).ok())?;
            let projected = backend.project(name, row.clone())?;
            let source = mongodb::bson::serialize_to_vec(&row)
                .map_err(|_| "catalog_export_invalid_record")?
                .len();
            let output = serde_json::to_vec(&projected)
                .map_err(|_| "catalog_export_invalid_record")?
                .len();
            budget.charged = catalog_snapshot_row_charge(budget.charged, charges, source, output)?;
            last = Some(id.to_owned());
            rows.push(projected);
        }
        if let Some(hook) = hook {
            hook.after_page(name, pages).await?;
        }
        if eof {
            let count = rows.len();
            let fields = catalog_snapshot_collection_fields(
                json!(rows),
                json!(count),
                json!(pages),
                json!(eof),
            );
            return Ok(Value::Object(Map::from_iter(fields.map(|(key, field)| {
                (
                    key.into(),
                    match field {
                        CatalogJsonField::Literal(value) => Value::String(value.into()),
                        CatalogJsonField::Observed(value) => value,
                    },
                )
            }))));
        }
    }
}

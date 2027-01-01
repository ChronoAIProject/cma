//! Dispatch measured operator commands through their existing read, HTTP and custody owners.

use std::{path::Path, time::Duration};

use cma_service_auth::mongodb_authority::MongoAuthorityMode;
use mongodb::{
    bson::{doc, Document},
    Client, Database,
};
use serde_json::{json, Value};

use crate::measured_capture_observation::{
    self, MeasuredCaptureBackend, MeasuredCaptureResult, MeasuredCollections, Result, UNAVAILABLE,
};
use crate::measured_capture_rules::{
    measured_batch_input, measured_deadline, measured_enabled, measured_index_authority,
    measured_legacy_writer, measured_operator_authority, measured_pending_schema,
    measured_required_schema, measured_route, measured_unique_output, measured_window,
    measured_window_input, measured_writer_floor, MeasuredBatch, MeasuredDeadline,
    MeasuredIndexAuthority, MeasuredRoute, MeasuredSchema, MeasuredWindow, AUTHORITY, INVALID,
    PREVIEW_INVALID,
};

const PREVIEW_UNAVAILABLE: &str =
    "measured preview could not establish a complete custody snapshot";

#[async_trait::async_trait]
pub trait MeasuredCommandBackend: MeasuredCaptureBackend {
    type Indexed: Sync;

    fn now(&self) -> u64;
    fn open_source(&self, uri: &str) -> Result<Self::Source>;
    fn minimum_grants(&self, status: &Document, database: &str) -> Result<()>;
    fn indexed_grant(&self, status: &Document, database: &str) -> bool;
    fn manifest_grant(&self, status: &Document, database: &str) -> bool;
    fn batch_grant(&self, status: &Document, database: &str) -> Result<()>;
    fn open_indexed(&self, database: &Database, floor: String) -> Result<Self::Indexed>;
    async fn indexed_migrations(&self, database: &Database) -> Result<usize>;
    async fn indexed_started(&self, database: &Database) -> Result<bool>;
    async fn batch_schema(&self, database: &Database) -> Result<bool>;
    async fn preview(
        &self,
        store: &Self::Store,
        anchor: &str,
        window: MeasuredWindow,
    ) -> Result<Value>;
    async fn begin_backfill(
        &self,
        indexed: &Self::Indexed,
        predecessor: Option<&str>,
    ) -> Result<()>;
    async fn advance_backfill(&self, indexed: &Self::Indexed) -> Result<(u64, bool)>;
    async fn certify(&self, indexed: &Self::Indexed) -> Result<Value>;
    fn read_batch_file(&self, path: &Path) -> Result<Vec<u8>>;
    fn require_batch_destination(&self, path: &Path) -> Result<()>;
    fn publish_batch(&self, path: &Path, bytes: &[u8]) -> Result<()>;
    async fn batch(
        &self,
        database: &Database,
        indexed: Option<Self::Indexed>,
        route: MeasuredBatch,
        bytes: &[u8],
    ) -> Result<(Vec<u8>, Value)>;
}

// formal: core — Use the proved command route, input window and timeout while passing effects to the original async ports. | measured_capture_rules::measured_route
pub async fn run<Backend: MeasuredCommandBackend>(
    backend: &Backend,
    arguments: &[String],
    collections: &MeasuredCollections,
) -> Result<Value> {
    let route = measured_route(arguments);
    match route {
        MeasuredRoute::Backfill(predecessor) => {
            index_command(backend, IndexCommand::Backfill(predecessor)).await
        }
        MeasuredRoute::Certify => index_command(backend, IndexCommand::Certify).await,
        MeasuredRoute::Batch(action) => batch_command(backend, arguments, action).await,
        MeasuredRoute::Preview => {
            let (anchor, window) = window_arguments(arguments, backend.now(), true)?;
            let database = open_database().await?;
            tokio::time::timeout(
                Duration::from_secs(measured_deadline(MeasuredDeadline::Preview)),
                async {
                    verify_authority(backend, &database).await?;
                    backend.require_schema(&database).await?;
                    let store = backend.capture_store(&database)?;
                    backend.preview(&store, anchor, window).await
                },
            )
            .await
            .map_err(|_| PREVIEW_UNAVAILABLE)?
        }
        MeasuredRoute::Capture => {
            let (sandbox, window) = window_arguments(arguments, backend.now(), false)?;
            let database = open_database().await?;
            let uri = std::env::var("CHRONO_USAGE_METRICS_URL").map_err(|_| UNAVAILABLE)?;
            let source = backend.open_source(&uri)?;
            tokio::time::timeout(
                Duration::from_secs(measured_deadline(MeasuredDeadline::Capture)),
                async {
                    verify_authority(backend, &database).await?;
                    let receipt = measured_capture_observation::execute(
                        backend,
                        &database,
                        &source,
                        sandbox,
                        window,
                        collections,
                    )
                    .await?;
                    match receipt {
                        MeasuredCaptureResult::NoObservations(receipt) => {
                            eprintln!("{receipt}");
                            Err("measured capture has no attributable observations in the window")
                        }
                        MeasuredCaptureResult::Captured(receipt) => Ok(receipt),
                    }
                },
            )
            .await
            .map_err(|_| UNAVAILABLE)?
        }
    }
}

// formal: core — Validate the original target and argument spans, parse decimal endpoints and apply measured_window to the same clock observation. | measured_capture_rules::measured_window
pub fn window_arguments(
    arguments: &[String],
    now: u64,
    preview: bool,
) -> Result<(&str, MeasuredWindow)> {
    let refusal = if preview { PREVIEW_INVALID } else { INVALID };
    let input = measured_window_input(arguments, preview).ok_or(refusal)?;
    let from = input.from.parse::<u64>().map_err(|_| refusal)?;
    let to = input.to.parse::<u64>().map_err(|_| refusal)?;
    Ok((input.target, measured_window(from, to, now).ok_or(refusal)?))
}

// formal: core — Apply measured_enabled and measured_operator_authority before opening MongoDB. | measured_capture_rules::measured_operator_authority
async fn open_database() -> Result<Database> {
    let enabled = std::env::var("CHRONO_MEASURED_CAPTURE_ENABLED").ok();
    if !measured_enabled(enabled.as_deref()) {
        return Err("measured capture is disabled");
    }
    let mode =
        MongoAuthorityMode::from_env("CHRONO_MONGODB_AUTHORITY_MODE").map_err(|_| AUTHORITY)?;
    if !measured_operator_authority(mode == MongoAuthorityMode::Isolated) {
        return Err(AUTHORITY);
    }
    let name = std::env::var("CHRONO_MONGODB_DATABASE").map_err(|_| UNAVAILABLE)?;
    let uri = std::env::var("CHRONO_MONGODB_URI").map_err(|_| UNAVAILABLE)?;
    let client = Client::with_uri_str(uri).await.map_err(|_| UNAVAILABLE)?;
    Ok(client.database(&name))
}

// formal: core — Apply measured_index_authority, measured_pending_schema and measured_legacy_writer to the original grant and migration observations. | measured_capture_rules::measured_index_authority
async fn verify_authority(
    backend: &impl MeasuredCommandBackend,
    database: &Database,
) -> Result<()> {
    let status = database
        .run_command(doc! {"connectionStatus":1,"showPrivileges":true})
        .await
        .map_err(|_| AUTHORITY)?;
    backend.minimum_grants(&status, database.name())?;
    let indexed_grant = backend.indexed_grant(&status, database.name());
    let indexed = indexed_store(backend, database)?.is_some();
    let manifest_grant = if indexed {
        false
    } else {
        backend.manifest_grant(&status, database.name())
    };
    match measured_index_authority(indexed, indexed_grant, manifest_grant) {
        MeasuredIndexAuthority::RequireSchema => {
            if !measured_pending_schema(backend.indexed_migrations(database).await?) {
                return Err("measured index requires its explicit schema migration");
            }
        }
        MeasuredIndexAuthority::MissingGrant => {
            return Err("measured index writer floor requires its matching isolated credential");
        }
        MeasuredIndexAuthority::CheckLegacyGeneration => {
            if !measured_legacy_writer(backend.indexed_started(database).await?) {
                return Err("measured index generation forbids legacy capture and finalization");
            }
        }
        MeasuredIndexAuthority::Ready => {}
    }
    Ok(())
}

// formal: core — Check the original optional writer-floor value and pass the accepted value to the existing constructor. | measured_capture_rules::measured_writer_floor
pub fn indexed_store<Backend: MeasuredCommandBackend>(
    backend: &Backend,
    database: &Database,
) -> Result<Option<Backend::Indexed>> {
    let observed = std::env::var_os("CHRONO_MEASURED_INDEX_WRITER_FLOOR_SHA256")
        .map(std::ffi::OsString::into_string)
        .transpose();
    measured_writer_floor(observed).map_err(|()| AUTHORITY)?
        .map(|floor| backend.open_indexed(database, floor))
        .transpose()
}

enum IndexCommand<'a> {
    Backfill(Option<&'a str>),
    Certify,
}

// formal: core — Execute the index action already selected by measured_route within measured_deadline. | measured_capture_rules::measured_deadline
async fn index_command(
    backend: &impl MeasuredCommandBackend,
    command: IndexCommand<'_>,
) -> Result<Value> {
    let database = open_database().await?;
    tokio::time::timeout(
        Duration::from_secs(measured_deadline(MeasuredDeadline::Index)),
        async {
            verify_authority(backend, &database).await?;
            backend.require_schema(&database).await?;
            let indexed = indexed_store(backend, &database)?.ok_or(AUTHORITY)?;
            match command {
                IndexCommand::Backfill(predecessor) => {
                    backend.begin_backfill(&indexed, predecessor).await?;
                    let (rows, exhausted) = backend.advance_backfill(&indexed).await?;
                    Ok(json!({"projected_rows":rows,"exhausted":exhausted}))
                }
                IndexCommand::Certify => backend.certify(&indexed).await,
            }
        },
    )
    .await
    .map_err(|_| UNAVAILABLE)?
}

// formal: core — Check the original batch arguments, enablement and output before running the timed batch and publishing its result. | measured_capture_rules::measured_batch_input
async fn batch_command(
    backend: &impl MeasuredCommandBackend,
    arguments: &[String],
    action: MeasuredBatch,
) -> Result<Value> {
    let input = measured_batch_input(arguments)
        .ok_or("measured evidence requires a private request and new output file")?;
    let enabled = std::env::var("CHRONO_MEASURED_BATCH_ENABLED").ok();
    if !measured_enabled(enabled.as_deref()) {
        return Err("measured finalization is disabled");
    }
    let bytes = backend.read_batch_file(Path::new(input.file))?;
    let output = Path::new(input.destination);
    backend.require_batch_destination(output)?;
    if !measured_unique_output(output.exists()) {
        return Err("measured evidence requires a new output file");
    }
    let database = open_database().await?;
    let (payload, receipt) = tokio::time::timeout(
        Duration::from_secs(measured_deadline(MeasuredDeadline::Batch)),
        execute_batch(backend, &database, action, &bytes),
    )
    .await
    .map_err(|_| UNAVAILABLE)??;
    backend.publish_batch(output, &payload)?;
    Ok(receipt)
}

// formal: core — Check the actual database authority and pending schema before dispatching the original batch bytes. | measured_capture_rules::measured_required_schema
async fn execute_batch(
    backend: &impl MeasuredCommandBackend,
    database: &Database,
    action: MeasuredBatch,
    bytes: &[u8],
) -> Result<(Vec<u8>, Value)> {
    verify_authority(backend, database).await?;
    let status = database
        .run_command(doc! {"connectionStatus":1,"showPrivileges":true})
        .await
        .map_err(|_| AUTHORITY)?;
    backend.batch_grant(&status, database.name())?;
    backend.require_schema(database).await?;
    measured_required_schema(
        MeasuredSchema::Batch,
        backend.batch_schema(database).await?,
    )?;
    let indexed = indexed_store(backend, database)?;
    backend.batch(database, indexed, action, bytes).await
}

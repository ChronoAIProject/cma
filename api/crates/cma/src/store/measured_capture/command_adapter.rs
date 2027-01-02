//! Bind Ops measured commands to the original metrics transport and custody stores.

use std::path::Path;

use cma_ops::{
    measured_capture_command::{self, MeasuredCommandBackend},
    measured_capture_observation::{
        MeasuredBindingFacts, MeasuredCaptureBackend, MeasuredCaptured, MeasuredCollections,
        Result, UNAVAILABLE,
    },
    measured_capture_rules::{
        measured_cutoff, measured_required_schema, MeasuredBatch, MeasuredSchema, MeasuredWindow,
        AUTHORITY, INVALID,
    },
};
use cma_service_auth::mongodb_authority::verify_shared_schema;
use layer2_core::sandbox_metrics::{
    measured_evidence::{capture_observations, MeasuredObservation},
    Binding, BindingKind, ProofStatus, Range,
};
use layer3_adapter::sandbox_metrics::{MetricsClient, RawPhysicalSeries, Selection, SourceMetric};
use serde_json::{json, Value};

use super::*;
use crate::store::{
    isolation, ledger_census::files, migrations::measured_custody_ready, sandbox_metric_bindings,
    usage_reports,
};

const PREVIEW_UNAVAILABLE: &str =
    "measured preview could not establish a complete custody snapshot";
const COLLECTIONS: MeasuredCollections = MeasuredCollections {
    control: usage_reports::CONTROL,
    bindings: sandbox_metric_bindings::COLLECTION,
};

struct Application;

#[async_trait::async_trait]
impl MeasuredCaptureBackend for Application {
    type Binding = Binding;
    type Source = MetricsClient;
    type Metric = SourceMetric;
    type Series = RawPhysicalSeries;
    type Observation = MeasuredObservation;
    type Store = MeasuredCapture;

    // formal: no decision — Decode the original binding document with the existing codec.
    fn decode_binding(&self, document: &Document) -> Result<Binding> {
        usage_reports::decode(document).map_err(|_| UNAVAILABLE)
    }

    // formal: no decision — Observe the original binding identities, proof and kind.
    fn binding<'a>(&self, binding: &'a Binding) -> MeasuredBindingFacts<'a> {
        MeasuredBindingFacts {
            sandbox: &binding.sandbox_id,
            owner: &binding.owner_subject,
            verified: matches!(binding.proof_status, ProofStatus::Verified),
            home: matches!(binding.kind, BindingKind::Home),
            pvc_name: &binding.volume_name,
            pvc_uid: &binding.volume_uid,
            pod_name: binding.pod_name.as_deref(),
            pod_uid: binding.pod_uid.as_deref(),
            container_id: binding.runtime_container_id.as_deref(),
        }
    }

    // formal: no decision — Use the existing binding bounds and usage interval intersection over the supplied window.
    fn active_window(&self, binding: &Binding, window: MeasuredWindow) -> MeasuredWindow {
        let active = binding.range(window.to).intersect(Range {
            from: window.from,
            to: window.to,
        });
        MeasuredWindow {
            from: active.from,
            to: active.to,
        }
    }

    // formal: no decision — Preserve the original transport metric order.
    fn metrics(&self) -> Vec<SourceMetric> {
        SourceMetric::ALL.to_vec()
    }

    // formal: no decision — Observe the original source metric kind.
    fn is_volume(&self, metric: SourceMetric) -> bool {
        metric.is_volume()
    }

    // formal: no decision — Encode the original source selection and export through the existing transport.
    async fn export_raw(
        &self,
        source: &MetricsClient,
        binding: &Binding,
        metric: SourceMetric,
        name: &str,
        window: MeasuredWindow,
    ) -> Result<Vec<RawPhysicalSeries>> {
        let selection = Selection {
            cluster: binding.cluster.clone(),
            namespace: binding.namespace.clone(),
            metric,
            names: vec![name.to_owned()],
            from: window.from,
            to: window.to,
        };
        source.export_raw(&selection).await.map_err(|_| UNAVAILABLE)
    }

    // formal: no decision — Borrow the exact source label selected by Ops.
    fn source_label<'a>(&self, series: &'a RawPhysicalSeries, name: &str) -> Option<&'a str> {
        series.label(name)
    }

    // formal: no decision — Observe the exact number of original transport samples.
    fn sample_count(&self, series: &RawPhysicalSeries) -> usize {
        series.samples().len()
    }

    // formal: no decision — Attribute the selected raw series using the existing usage codec and snapshot revision.
    fn attribute(
        &self,
        binding: &Binding,
        revision: u64,
        metric: SourceMetric,
        series: &[RawPhysicalSeries],
        active: MeasuredWindow,
    ) -> Result<Vec<MeasuredObservation>> {
        capture_observations(
            binding,
            revision,
            metric,
            series,
            Range {
                from: active.from,
                to: active.to,
            },
        )
        .map_err(|_| "measured capture could not attribute a source observation")
    }

    // formal: blocked — MongoDB migration inventory supplies the original readiness to the Ops measured_required_schema rule before capture. | store::measured_capture::command::tests::measured_capture_command_replays_a_partial_window_and_retains_a_dispute
    async fn require_schema(&self, database: &Database) -> Result<()> {
        measured_required_schema(
            MeasuredSchema::Capture,
            measured_custody_ready(database).await?,
        )
    }

    // formal: no decision — Preserve the measured writer and its optional indexed custody.
    fn capture_store(&self, database: &Database) -> Result<MeasuredCapture> {
        let store = MeasuredCapture::new(database);
        Ok(
            match measured_capture_command::indexed_store(self, database)? {
                Some(indexed) => store.with_indexed(indexed),
                None => store,
            },
        )
    }

    // formal: blocked — The measured MongoDB transaction returns its original Capture enum and the exhaustive projection supplies that observed outcome to Ops. | store::measured_capture::command::tests::measured_capture_command_replays_a_partial_window_and_retains_a_dispute
    async fn capture(
        &self,
        store: &MeasuredCapture,
        observation: &MeasuredObservation,
    ) -> Result<MeasuredCaptured> {
        Ok(
            match store.capture(observation).await.map_err(|_| UNAVAILABLE)? {
                Capture::Inserted => MeasuredCaptured::Inserted,
                Capture::Replay => MeasuredCaptured::Replayed,
                Capture::Disputed => MeasuredCaptured::Disputed,
            },
        )
    }
}

#[async_trait::async_trait]
impl MeasuredCommandBackend for Application {
    type Indexed = indexed::IndexedCustody;

    // formal: no decision — Observe the original usage reporting clock.
    fn now(&self) -> u64 {
        usage_reports::now()
    }

    // formal: no decision — Use the original internal metrics transport.
    fn open_source(&self, uri: &str) -> Result<Self::Source> {
        MetricsClient::internal(uri).map_err(|_| UNAVAILABLE)
    }

    // formal: no decision — Forward the original authority reply to the isolation and custody-grant ownership checks.
    fn minimum_grants(&self, status: &Document, database: &str) -> Result<()> {
        isolation::validate(status, database).map_err(|_| AUTHORITY)?;
        let custody = doc! {"privileges":[{
            "resource":{"db":database,"collection":COLLECTION},
            "actions":isolation::MEASURED_CUSTODY_ACTIONS,
        }]};
        verify_shared_schema(status, database, &custody).map_err(|_| AUTHORITY)
    }

    // formal: no decision — Observe the same exact indexed privilege set under the original database.
    fn indexed_grant(&self, status: &Document, database: &str) -> bool {
        use crate::store::migrations::measured_index::{BATCHES, MANIFESTS, PROJECTIONS};
        let grant = doc! {"privileges":[
            {"resource":{"db":database,"collection":PROJECTIONS},"actions":isolation::MEASURED_CUSTODY_ACTIONS},
            {"resource":{"db":database,"collection":BATCHES},"actions":isolation::MEASURED_CUSTODY_ACTIONS},
            {"resource":{"db":database,"collection":MANIFESTS},"actions":isolation::MEASURED_MANIFEST_ACTIONS},
        ]};
        verify_shared_schema(status, database, &grant).is_ok()
    }

    // formal: no decision — Observe the original read-only manifest grant for the legacy path.
    fn manifest_grant(&self, status: &Document, database: &str) -> bool {
        let grant = doc! {"privileges":[{"resource":{"db":database,
        "collection":crate::store::migrations::measured_index::MANIFESTS},"actions":["find"]}]};
        verify_shared_schema(status, database, &grant).is_ok()
    }

    // formal: no decision — Forward the original batch authority requirement to its verifier.
    fn batch_grant(&self, status: &Document, database: &str) -> Result<()> {
        let grant = doc! {"privileges":[{"resource":{"db":database,
        "collection":crate::store::migrations::measured_batches::COLLECTION},
        "actions":isolation::MEASURED_CUSTODY_ACTIONS}]};
        verify_shared_schema(status, database, &grant).map_err(|_| AUTHORITY)
    }

    // formal: no decision — Bind the original database and supplied writer-floor identity.
    fn open_indexed(&self, database: &Database, floor: String) -> Result<Self::Indexed> {
        indexed::IndexedCustody::new(database, floor).map_err(|_| AUTHORITY)
    }

    // formal: no decision — Return the number of originally pending index migration entries.
    async fn indexed_migrations(&self, database: &Database) -> Result<usize> {
        crate::store::migrations::measured_index::inspect(database)
            .await
            .map(|pending| pending.len())
    }

    // formal: no decision — Observe the original durable indexed generation.
    async fn indexed_started(&self, database: &Database) -> Result<bool> {
        indexed::started(database).await.map_err(|_| AUTHORITY)
    }

    // formal: no decision — Use the original measured batch migration inspection.
    async fn batch_schema(&self, database: &Database) -> Result<bool> {
        crate::store::migrations::measured_batches_ready(database).await
    }

    // formal: no decision — Send the original physical sample and window to the measured reader.
    async fn preview(
        &self,
        store: &MeasuredCapture,
        anchor: &str,
        window: MeasuredWindow,
    ) -> Result<Value> {
        store
            .preview(
                anchor,
                Range {
                    from: window.from,
                    to: window.to,
                },
            )
            .await
            .map_err(|_| PREVIEW_UNAVAILABLE)
    }

    // formal: no decision — Use the original transaction with the supplied predecessor.
    async fn begin_backfill(
        &self,
        indexed: &Self::Indexed,
        predecessor: Option<&str>,
    ) -> Result<()> {
        indexed
            .begin_current(predecessor)
            .await
            .map_err(|_| UNAVAILABLE)
    }

    // formal: no decision — Execute one original backfill step and return its receipt.
    async fn advance_backfill(&self, indexed: &Self::Indexed) -> Result<(u64, bool)> {
        indexed.advance().await.map_err(|_| UNAVAILABLE)
    }

    // formal: no decision — Use the original certification and JSON codec.
    async fn certify(&self, indexed: &Self::Indexed) -> Result<Value> {
        let proof = indexed.certify().await.map_err(|_| UNAVAILABLE)?;
        serde_json::to_value(proof).map_err(|_| UNAVAILABLE)
    }

    // formal: no decision — Use the original operator-only private input reader.
    fn read_batch_file(&self, path: &Path) -> Result<Vec<u8>> {
        files::read(path)
    }

    // formal: no decision — Validate the destination parent through the original filesystem owner.
    fn require_batch_destination(&self, path: &Path) -> Result<()> {
        files::require_parent(path)
    }

    // formal: no decision — Preserve the original immutable publication.
    fn publish_batch(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        files::publish(path, bytes)
    }

    // formal: blocked — Serde decodes the original selected batch request and MongoDB executes its read or write. The Ops measured_cutoff rule checks a decoded freeze cutoff before the write. | store::measured_capture::command::tests::measured_batch_rejects_future_freeze_before_database_access
    async fn batch(
        &self,
        database: &Database,
        indexed: Option<Self::Indexed>,
        route: MeasuredBatch,
        bytes: &[u8],
    ) -> Result<(Vec<u8>, Value)> {
        use super::ledger::{
            ExactPeriodReadRequest, FreezeRequest, MeasuredLedger, PeriodReadRequest, ReadRequest,
            SelectedWindow,
        };
        let mut ledger = MeasuredLedger::new(database);
        if let Some(indexed) = indexed {
            ledger = ledger.with_indexed(indexed);
        }
        let evidence = match route {
            MeasuredBatch::Period | MeasuredBatch::Replay => {
                let windows = match route {
                    MeasuredBatch::Period => {
                        let request: PeriodReadRequest =
                            serde_json::from_slice(bytes).map_err(|_| INVALID)?;
                        ledger.read_period(request).await
                    }
                    MeasuredBatch::Replay => {
                        let request: ExactPeriodReadRequest =
                            serde_json::from_slice(bytes).map_err(|_| INVALID)?;
                        ledger.read_exact_period(request).await
                    }
                    _ => unreachable!("selected period read"),
                }
                .map_err(|_| "measured period evidence is unavailable or incomplete")?;
                let receipt = json!({"selected":windows.iter().map(|batch| SelectedWindow {
                    revision: batch.revision(), reference: batch.reference(),
                }).collect::<Vec<_>>()});
                return Ok((
                    serde_json::to_vec(&windows).map_err(|_| UNAVAILABLE)?,
                    receipt,
                ));
            }
            MeasuredBatch::Freeze => {
                let request: FreezeRequest = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
                if !measured_cutoff(request.source_cutoff_ms, usage_reports::now()) {
                    return Err(INVALID);
                }
                ledger.freeze(request).await
            }
            MeasuredBatch::Evidence => {
                let request: ReadRequest = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
                ledger.read(request).await
            }
        }
        .map_err(|_| "measured batch evidence is unavailable or conflicts with retained custody")?;
        Ok((
            serde_json::to_vec(&evidence).map_err(|_| UNAVAILABLE)?,
            json!({"evidence_id":evidence.evidence_id(),"evidence_sha256":evidence.evidence_sha256(),"revision":evidence.revision()}),
        ))
    }
}

// formal: no decision — Forward the original arguments and migration-owned collection names to Ops.
pub(crate) async fn run(arguments: &[String]) -> Result<Value> {
    measured_capture_command::run(&Application, arguments, &COLLECTIONS).await
}

#[cfg(test)]
use cma_ops::measured_capture_rules::PREVIEW_INVALID;

#[cfg(test)]
fn invocation(arguments: &[String], now: u64) -> Result<(&str, Range)> {
    let (target, window) = measured_capture_command::window_arguments(arguments, now, false)?;
    Ok((
        target,
        Range {
            from: window.from,
            to: window.to,
        },
    ))
}

#[cfg(test)]
fn preview_invocation(arguments: &[String], now: u64) -> Result<(&str, Range)> {
    let (target, window) = measured_capture_command::window_arguments(arguments, now, true)?;
    Ok((
        target,
        Range {
            from: window.from,
            to: window.to,
        },
    ))
}

#[cfg(test)]
async fn execute(
    database: &Database,
    source: &MetricsClient,
    sandbox: &str,
    window: Range,
) -> Result<Value> {
    use cma_ops::measured_capture_observation::{self, MeasuredCaptureResult};
    match measured_capture_observation::execute(
        &Application,
        database,
        source,
        sandbox,
        MeasuredWindow {
            from: window.from,
            to: window.to,
        },
        &COLLECTIONS,
    )
    .await?
    {
        MeasuredCaptureResult::NoObservations(receipt)
        | MeasuredCaptureResult::Captured(receipt) => Ok(receipt),
    }
}

#[cfg(test)]
#[path = "command/tests.rs"]
mod tests;

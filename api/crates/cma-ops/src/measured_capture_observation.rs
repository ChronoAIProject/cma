//! Capture bounded observations only for the exact retained physical identities.

use mongodb::{
    bson::{doc, Document},
    Database,
};
use serde_json::{json, Value};

use crate::measured_capture_rules::{
    measured_active_window, measured_binding_observation, measured_binding_query_limit,
    measured_binding_set, measured_no_observations, measured_observation_budget,
    measured_observer_revision, measured_source_identity, measured_source_metric,
    measured_source_name, MeasuredSourceIdentity, MeasuredWindow, INVALID,
};

pub type Result<T> = std::result::Result<T, &'static str>;
pub const UNAVAILABLE: &str = "measured capture is unavailable or its write outcome is unresolved";

pub struct MeasuredCollections {
    pub control: &'static str,
    pub bindings: &'static str,
}

pub struct MeasuredBindingFacts<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub verified: bool,
    pub home: bool,
    pub pvc_name: &'a str,
    pub pvc_uid: &'a str,
    pub pod_name: Option<&'a str>,
    pub pod_uid: Option<&'a str>,
    pub container_id: Option<&'a str>,
}

pub enum MeasuredCaptured {
    Inserted,
    Replayed,
    Disputed,
}

pub enum MeasuredCaptureResult {
    NoObservations(Value),
    Captured(Value),
}

/// Use the original measured binding, source transport, attribution codec and fenced writer.
#[async_trait::async_trait]
pub trait MeasuredCaptureBackend: Sync {
    type Binding: Sync;
    type Source: Sync;
    type Metric: Copy + Send;
    type Series;
    type Observation: Sync;
    type Store: Sync;

    fn decode_binding(&self, document: &Document) -> Result<Self::Binding>;
    fn binding<'a>(&self, binding: &'a Self::Binding) -> MeasuredBindingFacts<'a>;
    fn active_window(&self, binding: &Self::Binding, window: MeasuredWindow) -> MeasuredWindow;
    fn metrics(&self) -> Vec<Self::Metric>;
    fn is_volume(&self, metric: Self::Metric) -> bool;
    async fn export_raw(
        &self,
        source: &Self::Source,
        binding: &Self::Binding,
        metric: Self::Metric,
        name: &str,
        active: MeasuredWindow,
    ) -> Result<Vec<Self::Series>>;
    fn source_label<'a>(&self, series: &'a Self::Series, name: &str) -> Option<&'a str>;
    fn sample_count(&self, series: &Self::Series) -> usize;
    fn attribute(
        &self,
        binding: &Self::Binding,
        revision: u64,
        metric: Self::Metric,
        series: &[Self::Series],
        active: MeasuredWindow,
    ) -> Result<Vec<Self::Observation>>;
    async fn require_schema(&self, database: &Database) -> Result<()>;
    fn capture_store(&self, database: &Database) -> Result<Self::Store>;
    async fn capture(
        &self,
        store: &Self::Store,
        observation: &Self::Observation,
    ) -> Result<MeasuredCaptured>;
}

// formal: core — Check original metric and source observations, then apply the observation budget before dispatching accepted observations. | measured_capture_rules::measured_observation_budget
pub async fn execute<Backend: MeasuredCaptureBackend>(
    backend: &Backend,
    database: &Database,
    source: &Backend::Source,
    sandbox: &str,
    window: MeasuredWindow,
    collections: &MeasuredCollections,
) -> Result<MeasuredCaptureResult> {
    backend.require_schema(database).await?;
    let (revision, bindings) =
        binding_snapshot(backend, database, sandbox, window, collections).await?;
    let mut observations = Vec::new();
    let mut incomplete = 0;
    let mut unattributed_series = 0_u64;
    let mut unattributed_samples = 0_u64;
    for binding in &bindings {
        let facts = backend.binding(binding);
        for metric in backend.metrics() {
            let volume = backend.is_volume(metric);
            if !measured_source_metric(volume, facts.home) {
                continue;
            }
            let active = backend.active_window(binding, window);
            if !measured_active_window(active) {
                incomplete += 1;
                continue;
            }
            let name =
                measured_source_name(volume, facts.pvc_name, facts.pod_name).ok_or(UNAVAILABLE)?;
            let mut series = backend
                .export_raw(source, binding, metric, name, active)
                .await?;
            series.retain(|row| {
                let verified = measured_series_matches(backend, row, &facts, volume);
                if !verified {
                    unattributed_series += 1;
                    unattributed_samples += backend.sample_count(row) as u64;
                }
                verified
            });
            let mut captured = backend.attribute(binding, revision, metric, &series, active)?;
            if measured_no_observations(captured.len()) {
                incomplete += 1;
            }
            if !measured_observation_budget(observations.len(), captured.len()) {
                return Err("measured capture exceeds its observation limit");
            }
            observations.append(&mut captured);
        }
    }
    if measured_no_observations(observations.len()) {
        return Ok(MeasuredCaptureResult::NoObservations(json!({
            "status":"no_attributable_observations","inserted":0,"replayed":0,"disputed":0,
            "incomplete_metric_intervals":incomplete,"bindings":bindings.len(),
            "unattributed_source_series":unattributed_series,"unattributed_source_samples":unattributed_samples,
        })));
    }
    let store = backend.capture_store(database)?;
    let (mut inserted, mut replayed, mut disputed) = (0, 0, 0);
    for observation in &observations {
        match backend.capture(&store, observation).await? {
            MeasuredCaptured::Inserted => inserted += 1,
            MeasuredCaptured::Replayed => replayed += 1,
            MeasuredCaptured::Disputed => disputed += 1,
        }
    }
    Ok(MeasuredCaptureResult::Captured(json!({
        "inserted":inserted,"replayed":replayed,"disputed":disputed,
        "incomplete_metric_intervals":incomplete,"bindings":bindings.len(),
        "unattributed_source_series":unattributed_series,"unattributed_source_samples":unattributed_samples,
    })))
}

// formal: core — Compare the source series labels with the original retained binding identities. | measured_capture_rules::measured_source_identity
fn measured_series_matches<Backend: MeasuredCaptureBackend>(
    backend: &Backend,
    row: &Backend::Series,
    binding: &MeasuredBindingFacts<'_>,
    volume: bool,
) -> bool {
    measured_source_identity(
        volume,
        MeasuredSourceIdentity {
            pvc: backend.source_label(row, "pvc_uid"),
            retained_pvc: binding.pvc_uid,
            pod: backend.source_label(row, "pod_uid"),
            retained_pod: binding.pod_uid,
            container: backend.source_label(row, "container_id"),
            retained_container: binding.container_id,
        },
    )
}

// formal: core — Apply measured_observer_revision, measured_binding_query_limit, measured_binding_observation and measured_binding_set to the original MongoDB snapshot. | measured_capture_rules::measured_binding_observation
async fn binding_snapshot<Backend: MeasuredCaptureBackend>(
    backend: &Backend,
    database: &Database,
    sandbox: &str,
    window: MeasuredWindow,
    collections: &MeasuredCollections,
) -> Result<(u64, Vec<Backend::Binding>)> {
    let mut session = database
        .client()
        .start_session()
        .snapshot(true)
        .await
        .map_err(|_| UNAVAILABLE)?;
    let control = database
        .collection::<Document>(collections.control)
        .find_one(doc! {"_id":"observer"})
        .session(&mut session)
        .await
        .map_err(|_| UNAVAILABLE)?
        .ok_or(UNAVAILABLE)?;
    let revision =
        measured_observer_revision(control.get_i64("revision").ok()).ok_or(UNAVAILABLE)?;
    let from = i64::try_from(window.from).map_err(|_| INVALID)?;
    let to = i64::try_from(window.to).map_err(|_| INVALID)?;
    let mut rows = database
        .collection::<Document>(collections.bindings)
        .find(doc! {"sandbox_id":sandbox,"valid_from":{"$lt":to},
        "$or":[{"valid_until":null},{"valid_until":{"$gt":from}}]})
        .sort(doc! {"valid_from":1,"_id":1})
        .limit(measured_binding_query_limit())
        .session(&mut session)
        .await
        .map_err(|_| UNAVAILABLE)?;
    let mut bindings = Vec::new();
    while let Some(row) = rows
        .next(&mut session)
        .await
        .transpose()
        .map_err(|_| UNAVAILABLE)?
    {
        let binding = backend.decode_binding(&row)?;
        let facts = backend.binding(&binding);
        let first_owner = bindings.first().map(|first| backend.binding(first).owner);
        if !measured_binding_observation(
            bindings.len(),
            facts.sandbox,
            sandbox,
            facts.verified,
            first_owner,
            facts.owner,
        ) {
            return Err(
                "measured capture could not establish one Sandbox owner and verified binding set",
            );
        }
        bindings.push(binding);
    }
    if !measured_binding_set(bindings.len()) {
        return Err("measured capture has no retained Sandbox bindings in the window");
    }
    Ok((revision, bindings))
}

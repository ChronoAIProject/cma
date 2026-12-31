//! Layer 3 typed request and observation for native Home snapshots.
use super::*;
use cma_sandbox_adapter::{
    native_home_snapshot_policy::{
        snapshot_ready_progress, snapshot_requires_source, snapshot_retains_evidence,
        snapshot_transition_identity,
    },
    native_home_snapshot_validation::{self as snapshot, SnapshotExpectation},
};

// formal: blocked — Qualify and encode the same typed request before observing provider state. | Layer 3 NativeHomeSnapshotRequest and Serde | Retain the exact desired spec and canonical request JSON. | native_home_snapshots::tests::desired_object_pins_complete_request_and_exact_labels
fn expectation<'a>(
    namespace: &'a str,
    deployment: &'a str,
    request: &'a NativeHomeSnapshotRequest,
) -> Result<SnapshotExpectation<'a>> {
    request.validate()?;
    let request_json = request_json(request)?;
    let spec = desired_spec(request);
    Ok(SnapshotExpectation {
        namespace,
        deployment,
        name: request.deterministic_name(),
        backup_of: &request.backup_of,
        backup_id: &request.backup_id,
        request_json,
        spec,
    })
}

// formal: blocked — Build and validate the original typed observation from actual provider facts. | Layer 3 snapshot receipt and Kubernetes request mapping | Preserve request validation, named content observation and receipt validation order. | native_home_snapshots::tests::source_missing_after_ready_cut_still_returns_handle
pub(super) async fn observe_snapshot(
    contents: &Api<DynamicObject>,
    namespace: &str,
    deployment: &str,
    request: &NativeHomeSnapshotRequest,
    object: &DynamicObject,
) -> Result<NativeHomeSnapshotObservation> {
    let expected = expectation(namespace, deployment, request)?;
    let observed = snapshot::observe_snapshot(
        contents,
        &expected,
        object,
        super::super::api_error,
        rejected,
    )
    .await?;
    let facts = observed.facts;
    let observation = NativeHomeSnapshotObservation {
        request: request.clone(),
        snapshot_name: expected.name,
        snapshot_uid: facts.uid,
        snapshot_content_name: facts.content_name,
        snapshot_content_uid: observed.content_uid,
        underlying_copy_handle: observed.handle,
        creation_time: facts.creation_time,
        ready: facts.ready,
    };
    observation.validate()?;
    Ok(observation)
}

#[cfg(test)]
pub(super) fn validate_snapshot(
    object: &DynamicObject,
    namespace: &str,
    deployment: &str,
    request: &NativeHomeSnapshotRequest,
) -> Result<snapshot::SnapshotFacts> {
    snapshot::validate_snapshot(object, &expectation(namespace, deployment, request)?)
        .map_err(rejected)
}

#[cfg(test)]
pub(super) fn validate_content(
    content: &DynamicObject,
    namespace: &str,
    snapshot_uid: &str,
    snapshot_name: &str,
) -> Result<(String, Option<String>)> {
    snapshot::validate_content(content, namespace, snapshot_uid, snapshot_name).map_err(rejected)
}

// formal: blocked — Compare the actual typed request and immutable identity prior to evidence transitions. | Layer 3 snapshot requests and typed receipt validation | Preserve both validation calls and pass each actual evidence field to the checked transition. | native_home_snapshots::tests::observations_reject_ready_evidence_replacement_and_regression
pub(super) fn validate_observation_transition(
    previous: &NativeHomeSnapshotObservation,
    observed: &NativeHomeSnapshotObservation,
) -> Result<()> {
    previous.validate()?;
    observed.validate()?;
    if previous.request != observed.request
        || !snapshot_transition_identity(
            &previous.snapshot_name,
            &observed.snapshot_name,
            &previous.snapshot_uid,
            &observed.snapshot_uid,
        )
        || !snapshot_retains_evidence(
            previous.creation_time.as_deref(),
            observed.creation_time.as_deref(),
        )
        || !snapshot_retains_evidence(
            previous.snapshot_content_name.as_deref(),
            observed.snapshot_content_name.as_deref(),
        )
        || !snapshot_retains_evidence(
            previous.snapshot_content_uid.as_deref(),
            observed.snapshot_content_uid.as_deref(),
        )
        || !snapshot_retains_evidence(
            previous.underlying_copy_handle.as_deref(),
            observed.underlying_copy_handle.as_deref(),
        )
        || !snapshot_ready_progress(previous.ready, observed.ready)
    {
        return Err(rejected("native home snapshot evidence changed"));
    }
    Ok(())
}

// formal: core — Pass the original retained creation time into the source guard rule. | cma_sandbox_adapter::agent_sandbox::pool::native_home_snapshot_policy::snapshot_requires_source
pub(super) fn source_required_for_observation(previous: &NativeHomeSnapshotObservation) -> bool {
    snapshot_requires_source(previous.creation_time.as_deref())
}

#[cfg(test)]
// formal: blocked — Preserve the provider creation-cut result in the original typed refusal. | Kubernetes snapshot JSON and Layer 3 error conversion | Pass the original provider object and preserve malformed status and creation-time errors. | native_home_snapshots::tests::malformed_creation_time_and_request_are_rejected
pub(super) fn object_reports_cut(object: &DynamicObject) -> Result<bool> {
    snapshot::object_reports_cut(object).map_err(rejected)
}

// formal: blocked — Build the original provider object from the typed request. | Serde and Kubernetes DynamicObject | Observe the same request JSON, exact labels and desired spec in the resulting object. | native_home_snapshots::tests::desired_object_pins_complete_request_and_exact_labels
pub(super) fn desired_snapshot(
    namespace: &str,
    deployment: &str,
    request: &NativeHomeSnapshotRequest,
) -> Result<DynamicObject> {
    snapshot::desired_snapshot(&expectation(namespace, deployment, request)?).map_err(rejected)
}

// formal: no decision — Pass the original class and PVC name to the provider spec constructor.
pub(super) fn desired_spec(request: &NativeHomeSnapshotRequest) -> serde_json::Value {
    snapshot::desired_spec(&request.snapshot_class, &request.source.pvc_name)
}

// formal: blocked — Serialize the original typed request for its provider annotation. | Serde JSON | Preserve the exact request or the existing typed serialization refusal. | native_home_snapshots::tests::desired_object_pins_complete_request_and_exact_labels
pub(super) fn request_json(request: &NativeHomeSnapshotRequest) -> Result<String> {
    serde_json::to_string(request)
        .map_err(|_| rejected("native home snapshot request is not serializable"))
}

// formal: blocked — Forward the original six identity fields and epoch to native name framing. | Provider naming and digest encoding | Preserve the exact borrowed fields and deterministic name returned for the original intent. | native_home_snapshots::tests::desired_object_pins_complete_request_and_exact_labels
pub(super) fn snapshot_name(request: &NativeHomeSnapshotRequest) -> String {
    snapshot::snapshot_name(request.identity())
}

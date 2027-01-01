//! Native home backup snapshots. This path is independent from legacy home snapshots.

use super::{rejected, AgentSandboxPools, Result};
use cma_sandbox_adapter::{
    native_home_snapshot_policy::snapshot_namespace_matches,
    native_home_snapshot_validation::SnapshotNameInput,
    native_home_snapshots::{
        create_or_observe_snapshot, reobserve_snapshot, validate_snapshot_observation,
        validate_snapshot_request, verify_snapshot_source, SnapshotObservationEvidence,
    },
};
use kube::api::{Api, DynamicObject};
#[cfg(test)]
use kube::ResourceExt;
use serde::{Deserialize, Serialize};

#[cfg(test)]
use cma_sandbox_adapter::native_home_snapshot_validation::{
    BACKUP_ID_LABEL, BACKUP_OF_LABEL, REQUEST_ANNOTATION,
};

/// The source identity is frozen before a native backup effect is attempted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeHomeSnapshotSource {
    pub namespace: String,
    pub pvc_name: String,
    pub pvc_uid: String,
}

/// Native capture intent. `backup_id` and `backup_of` are also deterministic labels.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeHomeSnapshotRequest {
    pub backup_id: String,
    pub backup_of: String,
    pub epoch: u64,
    pub snapshot_class: String,
    pub source: NativeHomeSnapshotSource,
}

impl NativeHomeSnapshotRequest {
    // formal: blocked — Validate the original typed request. | Wire and Kubernetes request field validation | Project the exact epoch, capture labels, source name and source UID into Adapter and preserve its refusal. | native_home_snapshots::tests::malformed_creation_time_and_request_are_rejected
    pub fn validate(&self) -> Result<()> {
        validate_snapshot_request(self.identity()).map_err(rejected)
    }

    // formal: no decision — Borrow the exact retained source and backup identity.
    fn identity(&self) -> SnapshotNameInput<'_> {
        SnapshotNameInput {
            backup_id: &self.backup_id,
            backup_of: &self.backup_of,
            namespace: &self.source.namespace,
            pvc_name: &self.source.pvc_name,
            pvc_uid: &self.source.pvc_uid,
            snapshot_class: &self.snapshot_class,
            epoch: self.epoch,
        }
    }

    /// The name is stable for the complete immutable capture intent.
    pub fn deterministic_name(&self) -> String {
        snapshot_name(self)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeHomeSnapshotObservation {
    pub request: NativeHomeSnapshotRequest,
    pub snapshot_name: String,
    pub snapshot_uid: String,
    pub snapshot_content_name: Option<String>,
    pub snapshot_content_uid: Option<String>,
    pub underlying_copy_handle: Option<String>,
    pub creation_time: Option<String>,
    pub ready: bool,
}

impl NativeHomeSnapshotObservation {
    // formal: blocked — Retain the typed request check before the native observation check. | Layer 3 typed request and provider creation-time validation | Pass the observed identity and each optional piece of evidence to Adapter in the original order. | native_home_snapshots::tests::pending_observation_can_gain_only_new_evidence
    pub fn validate(&self) -> Result<()> {
        self.request.validate()?;
        validate_snapshot_observation(
            SnapshotObservationEvidence {
                name: &self.snapshot_name,
                uid: &self.snapshot_uid,
                creation_time: self.creation_time.as_deref(),
                content_name: self.snapshot_content_name.as_deref(),
                content_uid: self.snapshot_content_uid.as_deref(),
                handle: self.underlying_copy_handle.as_deref(),
                ready: self.ready,
            },
            &self.request.deterministic_name(),
        )
        .map_err(rejected)
    }
}

impl AgentSandboxPools {
    /// Create or claim one deterministic VolumeSnapshot, then observe it by name.
    // formal: blocked — Preserve typed request, namespace and final observation checks around the provider driver. | Layer 3 snapshot request and typed Home | Admit the original request and carry the original source and observation callbacks. | native_home_snapshots::tests::source_missing_before_cut_fails_without_creating_snapshot
    pub async fn create_or_observe_native_home_snapshot(
        &self,
        request: &NativeHomeSnapshotRequest,
    ) -> Result<NativeHomeSnapshotObservation> {
        request.validate()?;
        self.require_native_namespace(request)?;
        let observed = create_or_observe_snapshot(
            &self.native_snapshots,
            &request.deterministic_name(),
            || desired_snapshot(&self.config.namespace, &self.config.deployment, request),
            || self.verify_native_source(request),
            |snapshot| async move {
                observe_snapshot(
                    &self.native_snapshot_contents,
                    &self.config.namespace,
                    &self.config.deployment,
                    request,
                    &snapshot,
                )
                .await
            },
            super::api_error,
            rejected,
        )
        .await?;
        observed.validate()?;
        Ok(observed)
    }

    /// Re-observe a previously claimed snapshot.
    // formal: blocked — Preserve the typed previous observation and verify the retained transition. | Layer 3 typed receipt and provider read driver | Authorize the original namespace and apply the original transition checks. | native_home_snapshots::tests::reobserve_contracts::same_name_replacements_refuse_through_the_adapter_without_effects
    pub async fn observe_native_home_snapshot(
        &self,
        previous: &NativeHomeSnapshotObservation,
    ) -> Result<NativeHomeSnapshotObservation> {
        previous.validate()?;
        let request = &previous.request;
        self.require_native_namespace(request)?;
        let observed = reobserve_snapshot(
            &self.native_snapshots,
            &previous.snapshot_name,
            source_required_for_observation(previous),
            || self.verify_native_source(request),
            |snapshot| async move {
                observe_snapshot(
                    &self.native_snapshot_contents,
                    &self.config.namespace,
                    &self.config.deployment,
                    request,
                    &snapshot,
                )
                .await
            },
            super::api_error,
        )
        .await?;
        validate_observation_transition(previous, &observed)?;
        Ok(observed)
    }

    // formal: core — Apply the original namespace equality before provider I/O. | cma_sandbox_adapter::agent_sandbox::pool::native_home_snapshot_policy::snapshot_namespace_matches
    fn require_native_namespace(&self, request: &NativeHomeSnapshotRequest) -> Result<()> {
        if !snapshot_namespace_matches(&request.source.namespace, &self.config.namespace) {
            return Err(rejected(
                "native home snapshot source is outside CMA namespace",
            ));
        }
        Ok(())
    }

    // formal: blocked — Read the original named PVC with its namespace and UID. | Kubernetes provider GET | Carry the original identity and return the exact provider refusal. | native_home_snapshots::tests::source_missing_before_cut_fails_without_creating_snapshot
    async fn verify_native_source(&self, request: &NativeHomeSnapshotRequest) -> Result<()> {
        verify_snapshot_source(
            &self.volumes,
            &request.source.pvc_name,
            &request.source.namespace,
            &request.source.pvc_uid,
            super::api_error,
            rejected,
        )
        .await
    }
}

#[path = "native_home_snapshot_validation_caller.rs"]
mod validation;
use validation::*;

#[cfg(test)]
#[path = "native_home_snapshots_tests.rs"]
mod tests;

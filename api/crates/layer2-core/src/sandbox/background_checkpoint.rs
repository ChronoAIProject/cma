//! Restartable exports from an immutable disk without holding live writers.

use cma_sandbox_domain::background_checkpoint_validation::{
    background_capture_publication, background_capture_view, background_export_inputs,
};
use cma_sandbox_domain::retained_checkpoint_callers::{
    BackgroundCheckpointFacts, background_checkpoint_facts_valid, checked_background_snapshot,
    checked_background_upload,
};
use cma_sandbox_domain::retained_home_callers::checked_retained_pair;
use layer3_adapter::{
    HomeSnapshotConversationIdentity, HomeSnapshotExportJobObservation, HomeSnapshotExportJobPhase,
    HomeSnapshotExportJobRequest, HomeSnapshotExportReceipt, HomeSnapshotExportRequest,
    HomeSnapshotObservation, HomeSnapshotRequest, HomeSnapshotViewObservation,
};
use serde::{Deserialize, Serialize};

use super::{RuntimeBinding, Sandbox, SandboxCheckpointRef, SandboxModelError, SandboxStatus};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxBackgroundCheckpointPlan {
    pub snapshot: HomeSnapshotRequest,
    pub runtime: RuntimeBinding,
    pub conversations: Vec<HomeSnapshotConversationIdentity>,
    pub image: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxBackgroundCheckpointProgress {
    pub snapshot: Option<HomeSnapshotObservation>,
    pub view: Option<HomeSnapshotViewObservation>,
    pub job: Option<HomeSnapshotExportJobObservation>,
    pub uploaded: Option<HomeSnapshotExportReceipt>,
    pub published: bool,
    pub cancelled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxBackgroundCheckpoint {
    pub plan: SandboxBackgroundCheckpointPlan,
    pub progress: SandboxBackgroundCheckpointProgress,
    pub started_at: String,
    pub work: BackgroundCheckpointWork,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackgroundCheckpointLease {
    pub holder: String,
    pub fence: u64,
    pub expires_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackgroundCheckpointWork {
    pub ready_at: String,
    pub next_fence: u64,
    pub attempts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease: Option<BackgroundCheckpointLease>,
    #[serde(
        default,
        skip_serializing,
        rename = "step",
        deserialize_with = "read_export_marker"
    )]
    _historical_marker: (),
}

fn read_export_marker<'de, D: serde::Deserializer<'de>>(value: D) -> Result<(), D::Error> {
    #[derive(Deserialize)]
    #[serde(tag = "kind", deny_unknown_fields)]
    enum Marker {
        #[serde(rename = "run_lifecycle_operation")]
        OfflineExport,
    }
    Marker::deserialize(value).map(|_| ())
}

impl BackgroundCheckpointWork {
    pub fn is_due(&self, at: &str) -> bool {
        self.ready_at.as_str() <= at
            && self
                .lease
                .as_ref()
                .is_none_or(|lease| lease.expires_at.as_str() <= at)
    }

    fn claim(
        &mut self,
        holder: String,
        at: &str,
        expires_at: String,
    ) -> Result<(), SandboxModelError> {
        if holder.trim().is_empty() || expires_at.as_str() <= at || !self.is_due(at) {
            return Err(invalid());
        }
        let fence = self.next_fence;
        self.next_fence = fence.checked_add(1).ok_or_else(invalid)?;
        self.lease = Some(BackgroundCheckpointLease {
            holder,
            fence,
            expires_at,
        });
        Ok(())
    }

    fn release(&mut self, ready_at: String) -> Result<(), SandboxModelError> {
        self.attempts = self.attempts.checked_add(1).ok_or_else(invalid)?;
        self.ready_at = ready_at;
        self.lease = None;
        Ok(())
    }
}

impl SandboxBackgroundCheckpoint {
    pub fn public_phase(&self) -> &'static str {
        let progress = &self.progress;
        if progress.cancelled {
            "cancelled"
        } else if progress.published {
            "saved"
        } else if progress.uploaded.is_some() {
            "finishing"
        } else if progress
            .job
            .as_ref()
            .is_some_and(|job| job.phase == HomeSnapshotExportJobPhase::Ready)
        {
            "uploading"
        } else if progress.job.is_some() {
            "exporting"
        } else if progress
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.ready)
        {
            "preparing_export"
        } else {
            "capturing"
        }
    }
    // formal: no decision — Select the original snapshot and generation via cma_sandbox_domain::background_checkpoint_validation::background_export_inputs, then validate the resulting typed export and unchanged roster. Case sandbox::background_checkpoint::tests::background_checkpoint_publishes_frozen_evidence_after_live_agent_advances
    pub fn export_request(&self) -> Result<HomeSnapshotExportRequest, SandboxModelError> {
        let (observation, runtime_generation) = background_export_inputs(
            self.progress.snapshot.as_ref(),
            self.plan.runtime.provision_generation,
        )
        .ok_or_else(invalid)?;
        let request = HomeSnapshotExportRequest {
            snapshot: self.plan.snapshot.clone(),
            observation: observation.clone(),
            runtime_generation,
            conversations: self.plan.conversations.clone(),
        };
        request.validate().map_err(|_| invalid())?;
        Ok(request)
    }

    // formal: no decision — Feed the original export result and optional view to cma_sandbox_domain::retained_home_callers::checked_retained_pair, then validate the typed Job request. Case sandbox::background_checkpoint::tests::background_checkpoint_publishes_frozen_evidence_after_live_agent_advances
    pub fn job_request(&self) -> Result<HomeSnapshotExportJobRequest, SandboxModelError> {
        let (export, view) = checked_retained_pair(
            self.export_request(),
            self.progress.view.as_ref(),
            invalid(),
        )?;
        let request = HomeSnapshotExportJobRequest {
            export,
            view: view.receipt.clone(),
            attempt: 1,
            image: self.plan.image.clone(),
        };
        request.validate().map_err(|_| invalid())?;
        Ok(request)
    }

    pub fn source_is_current(&self, sandbox: &Sandbox) -> bool {
        sandbox.status == SandboxStatus::Active
            && sandbox.in_flight_operation().is_none()
            && sandbox.lifecycle.checkpoint_capture.is_none()
            && sandbox.runtime.as_ref() == Some(&self.plan.runtime)
            && sandbox
                .lifecycle
                .home
                .as_ref()
                .and_then(|home| home.attachment())
                == Some(self.plan.snapshot.home.clone())
            && sandbox
                .lifecycle
                .checkpoints
                .latest
                .as_ref()
                .is_none_or(|latest| latest.epoch < self.plan.snapshot.epoch)
    }

    // formal: no decision — Validate the typed snapshot, export, view, Job and upload in recorded order. Use cma_sandbox_domain::retained_checkpoint_callers::background_checkpoint_facts_valid, cma_sandbox_domain::retained_checkpoint_callers::checked_background_snapshot and cma_sandbox_domain::retained_checkpoint_callers::checked_background_upload on the original observations. Classify the actual Job phase with cma_sandbox_contract::home_snapshot_job::HomeSnapshotExportJobPhase::is_ready, then apply cma_sandbox_domain::background_checkpoint_validation::background_capture_view and cma_sandbox_domain::background_checkpoint_validation::background_capture_publication. Case sandbox::background_checkpoint::tests::retained_background_checkpoint_checks_each_original_progress_record
    pub(super) fn validate(&self, sandbox: &Sandbox) -> Result<(), SandboxModelError> {
        self.plan.snapshot.validate().map_err(|_| invalid())?;
        if !background_checkpoint_facts_valid(BackgroundCheckpointFacts {
            home_sandbox: &self.plan.snapshot.home.request.sandbox_id,
            sandbox: sandbox.id.as_str(),
            epoch: self.plan.snapshot.epoch,
            high_water: sandbox.lifecycle.checkpoint_epoch_high_water,
            capture: &self.plan.snapshot.capture_id,
            expected_capture: &format!("{}-checkpoint-{}", sandbox.id, self.plan.snapshot.epoch),
            started_at: crate::seconds_from_rfc3339(&self.started_at),
            ready_at: crate::seconds_from_rfc3339(&self.work.ready_at),
            next_fence: self.work.next_fence,
            lease: self.work.lease.as_ref().map(|lease| {
                (
                    lease.holder.as_str(),
                    lease.fence,
                    crate::seconds_from_rfc3339(&lease.expires_at),
                )
            }),
            published: self.progress.published,
            cancelled: self.progress.cancelled,
            generation: self.plan.runtime.provision_generation,
        }) {
            return Err(invalid());
        }
        HomeSnapshotExportRequest::validate_conversations(&self.plan.conversations)
            .map_err(|_| invalid())?;
        HomeSnapshotExportJobRequest::validate_image(&self.plan.image).map_err(|_| invalid())?;
        let snapshot = self.progress.snapshot.as_ref().map(|snapshot| {
            (
                snapshot
                    .receipt
                    .validate_for(&self.plan.snapshot)
                    .map_err(|_| invalid()),
                snapshot.ready,
            )
        });
        if checked_background_snapshot(snapshot)? {
            self.export_request()?;
        }
        if let Some(view) = &self.progress.view {
            view.receipt
                .validate_for(&self.export_request()?)
                .map_err(|_| invalid())?;
        }
        if let Some(job) = &self.progress.job {
            let request = self.job_request()?;
            job.receipt.validate_for(&request).map_err(|_| invalid())?;
            job.view
                .receipt
                .validate_for(&request.export)
                .map_err(|_| invalid())?;
            if !background_capture_view(
                (
                    &job.view.receipt.request_sha256,
                    &job.view.receipt.volume_reference,
                    &job.view.receipt.volume_generation,
                ),
                (
                    &request.view.request_sha256,
                    &request.view.volume_reference,
                    &request.view.volume_generation,
                ),
                job.phase.is_ready(),
                job.view.bound_volume.as_deref(),
            ) {
                return Err(invalid());
            }
        }
        let uploaded = checked_background_upload(
            self.progress.uploaded.as_ref(),
            self.progress
                .job
                .as_ref()
                .map(|job| job.phase.is_ready()),
            invalid(),
        )?;
        if let Some(uploaded) = uploaded {
            uploaded
                .validate_for(&self.export_request()?)
                .map_err(|_| invalid())?;
        }
        if !background_capture_publication(
            self.progress.published,
            self.progress.uploaded.is_some(),
        ) {
            return Err(invalid());
        }
        Ok(())
    }
}

impl Sandbox {
    pub fn begin_background_checkpoint(
        &mut self,
        plan: SandboxBackgroundCheckpointPlan,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.validate()?;
        if self.lifecycle.background_checkpoint.is_some()
            || self.work.lease.is_some()
            || plan.snapshot.epoch != self.next_checkpoint_epoch()?
        {
            return Err(invalid());
        }
        let capture = SandboxBackgroundCheckpoint {
            plan,
            progress: SandboxBackgroundCheckpointProgress::default(),
            started_at: at.clone(),
            work: BackgroundCheckpointWork {
                ready_at: at.clone(),
                next_fence: 1,
                attempts: 0,
                lease: None,
                _historical_marker: (),
            },
        };
        if !capture.source_is_current(self) {
            return Err(invalid());
        }
        let mut next = self.clone();
        next.lifecycle.checkpoint_epoch_high_water = capture.plan.snapshot.epoch;
        next.lifecycle.background_checkpoint = Some(Box::new(capture));
        self.publish_background_change(next, at)
    }

    pub fn claim_background_checkpoint(
        &mut self,
        holder: String,
        at: String,
        expires_at: String,
    ) -> Result<(), SandboxModelError> {
        let mut next = self.clone();
        next.lifecycle
            .background_checkpoint
            .as_mut()
            .ok_or_else(invalid)?
            .work
            .claim(holder, &at, expires_at)?;
        self.publish_background_change(next, at)
    }

    /// One provider result at a time; recorded allocation identities never change.
    pub fn advance_background_checkpoint(
        &mut self,
        progress: SandboxBackgroundCheckpointProgress,
        holder: &str,
        fence: u64,
        at: String,
        ready_at: String,
    ) -> Result<(), SandboxModelError> {
        let capture = self.require_background_claim(holder, fence, &at)?;
        if ready_at < at || !progress_successor(&capture.progress, &progress) {
            return Err(invalid());
        }
        let mut next = self.clone();
        let capture = next
            .lifecycle
            .background_checkpoint
            .as_mut()
            .ok_or_else(invalid)?;
        capture.progress = progress;
        capture.work.release(ready_at)?;
        self.publish_background_change(next, at)
    }

    pub fn publish_background_checkpoint(
        &mut self,
        checkpoint: SandboxCheckpointRef,
        holder: &str,
        fence: u64,
        at: String,
    ) -> Result<(), SandboxModelError> {
        let capture = self.require_background_claim(holder, fence, &at)?;
        if !capture.source_is_current(self)
            || self.work.lease.is_some()
            || capture.progress.cancelled
            || capture.progress.published
        {
            return Err(invalid());
        }
        checkpoint.validate_export(
            &capture.export_request()?,
            capture.progress.uploaded.as_ref().ok_or_else(invalid)?,
        )?;
        let mut next = self.clone();
        next.lifecycle.checkpoints.publish(checkpoint)?;
        let capture = next
            .lifecycle
            .background_checkpoint
            .as_mut()
            .ok_or_else(invalid)?;
        capture.progress.published = true;
        capture.work.release(at.clone())?;
        self.publish_background_change(next, at)
    }

    pub fn complete_background_checkpoint_cleanup(
        &mut self,
        holder: &str,
        fence: u64,
        at: String,
    ) -> Result<(), SandboxModelError> {
        let capture = self.require_background_claim(holder, fence, &at)?;
        if !capture.progress.published && !capture.progress.cancelled {
            return Err(invalid());
        }
        let mut next = self.clone();
        next.lifecycle.background_checkpoint = None;
        self.publish_background_change(next, at)
    }

    fn require_background_claim(
        &self,
        holder: &str,
        fence: u64,
        at: &str,
    ) -> Result<&SandboxBackgroundCheckpoint, SandboxModelError> {
        self.validate()?;
        let capture = self
            .lifecycle
            .background_checkpoint
            .as_deref()
            .ok_or_else(invalid)?;
        if capture.work.lease.as_ref().is_none_or(|lease| {
            lease.holder != holder || lease.fence != fence || lease.expires_at.as_str() <= at
        }) {
            return Err(invalid());
        }
        Ok(capture)
    }

    fn publish_background_change(
        &mut self,
        mut next: Self,
        at: String,
    ) -> Result<(), SandboxModelError> {
        if crate::seconds_from_rfc3339(&at).is_none() || at < self.updated_at {
            return Err(invalid());
        }
        next.revision = self.revision.checked_add(1).ok_or_else(invalid)?;
        next.updated_at = at;
        next.validate()?;
        *self = next;
        Ok(())
    }
}

fn progress_successor(
    old: &SandboxBackgroundCheckpointProgress,
    next: &SandboxBackgroundCheckpointProgress,
) -> bool {
    if old == next {
        return true;
    }
    if old.published || old.cancelled || next.published {
        return false;
    }
    let mut expected = old.clone();
    if next.cancelled {
        expected.cancelled = true;
    } else if old.snapshot != next.snapshot {
        let Some(snapshot) = &next.snapshot else {
            return false;
        };
        if old.snapshot.as_ref().is_some_and(|prior| {
            prior.ready
                || prior.receipt != snapshot.receipt
                || (prior.captured_at.is_some() && prior.captured_at != snapshot.captured_at)
        }) {
            return false;
        }
        expected.snapshot = next.snapshot.clone();
    } else if old.view != next.view {
        if old.view.is_some() || next.view.is_none() {
            return false;
        }
        expected.view = next.view.clone();
    } else if old.job != next.job {
        let Some(job) = &next.job else {
            return false;
        };
        if old.job.as_ref().is_some_and(|prior| {
            prior.receipt != job.receipt
                || prior.view.receipt != job.view.receipt
                || (prior.view.bound_volume.is_some()
                    && prior.view.bound_volume != job.view.bound_volume)
                || match prior.phase {
                    HomeSnapshotExportJobPhase::Ready | HomeSnapshotExportJobPhase::Failed => true,
                    HomeSnapshotExportJobPhase::Exporting => {
                        job.phase == HomeSnapshotExportJobPhase::Pending
                    }
                    HomeSnapshotExportJobPhase::Pending => false,
                }
        }) {
            return false;
        }
        expected.job = next.job.clone();
    } else if old.uploaded != next.uploaded {
        if old.uploaded.is_some() || next.uploaded.is_none() {
            return false;
        }
        expected.uploaded = next.uploaded.clone();
    } else {
        return false;
    }
    expected == *next
}

fn invalid() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.background_checkpoint")
}

#[cfg(test)]
#[path = "background_checkpoint_tests.rs"]
mod tests;

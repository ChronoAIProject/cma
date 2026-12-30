//! Retained offline checkpoint metadata and progress.

use cma_runtime_wire::home_snapshot::{HomeSnapshotObservation, HomeSnapshotRequest};
use cma_runtime_wire::home_snapshot_export::{
    HomeSnapshotConversationIdentity, HomeSnapshotExportReceipt, HomeSnapshotExportRequest,
};
use cma_sandbox_contract::home_snapshot_job::{
    HomeSnapshotExportJobObservation, HomeSnapshotExportJobPhase, HomeSnapshotExportJobRequest,
    HomeSnapshotJobPolicy,
};
use cma_sandbox_contract::home_snapshot_view::HomeSnapshotViewObservation;
use cma_sandbox_contract::native_pool::CleanupRequest;
use cma_types::SandboxId;
use serde::{Deserialize, Serialize};

use crate::home::SandboxHome;
use crate::runtime_binding::RuntimeBinding;
use crate::status::SandboxStatus;
use crate::SandboxModelError;

/// Borrow checkpoint source facts from one current Sandbox.
pub trait BackgroundCheckpointSource<Request> {
    fn checkpoint_sandbox_id(&self) -> &SandboxId;
    fn checkpoint_status(&self) -> SandboxStatus;
    fn checkpoint_has_in_flight_operation(&self) -> bool;
    fn checkpoint_has_writer_hold(&self) -> bool;
    fn checkpoint_runtime(&self) -> Option<&RuntimeBinding>;
    fn checkpoint_home(&self) -> Option<&SandboxHome<Request>>;
    fn checkpoint_latest_epoch(&self) -> Option<u64>;
    fn checkpoint_reserved_epoch(&self) -> u64;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxBackgroundCheckpointPlan<Request> {
    pub snapshot: HomeSnapshotRequest<Request>,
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
pub struct SandboxBackgroundCheckpoint<Request> {
    pub plan: SandboxBackgroundCheckpointPlan<Request>,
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
    /// Initialize a capture's work at the admitted time.
    // formal: no decision — Preserve the supplied time and initialize counters and empty custody.
    pub fn new(ready_at: String) -> Self {
        Self {
            ready_at,
            next_fence: 1,
            attempts: 0,
            lease: None,
            _historical_marker: (),
        }
    }

    // formal: open — Prove both retained schedule and expiry bounds.
    pub fn is_due(&self, at: &str) -> bool {
        self.ready_at.as_str() <= at
            && self
                .lease
                .as_ref()
                .is_none_or(|lease| lease.expires_at.as_str() <= at)
    }

    // formal: open — Prove holder and expiry refusal and the exact successor lease and fence.
    pub fn claim(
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

    // formal: open — Prove checked attempt succession, schedule and released lease.
    pub fn release(&mut self, ready_at: String) -> Result<(), SandboxModelError> {
        self.attempts = self.attempts.checked_add(1).ok_or_else(invalid)?;
        self.ready_at = ready_at;
        self.lease = None;
        Ok(())
    }
}

impl<Request: HomeSnapshotJobPolicy + CleanupRequest + Clone> SandboxBackgroundCheckpoint<Request> {
    // formal: open — Prove phase precedence from retained provider observations.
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
    // formal: open — Prove request fields and refusal priority before provider validation.
    pub fn export_request(&self) -> Result<HomeSnapshotExportRequest<Request>, SandboxModelError> {
        let request = HomeSnapshotExportRequest {
            snapshot: self.plan.snapshot.clone(),
            observation: self.progress.snapshot.clone().ok_or_else(invalid)?,
            runtime_generation: self.plan.runtime.provision_generation.ok_or_else(invalid)?,
            conversations: self.plan.conversations.clone(),
        };
        request.validate().map_err(|_| invalid())?;
        Ok(request)
    }

    // formal: open — Prove exact view, export, attempt and image before provider validation.
    pub fn job_request(&self) -> Result<HomeSnapshotExportJobRequest<Request>, SandboxModelError> {
        let request = HomeSnapshotExportJobRequest {
            export: self.export_request()?,
            view: self
                .progress
                .view
                .as_ref()
                .ok_or_else(invalid)?
                .receipt
                .clone(),
            attempt: 1,
            image: self.plan.image.clone(),
        };
        request.validate().map_err(|_| invalid())?;
        Ok(request)
    }

    // formal: open — Prove current Sandbox and exact original source custody.
    pub fn source_is_current(&self, sandbox: &impl BackgroundCheckpointSource<Request>) -> bool {
        sandbox.checkpoint_status() == SandboxStatus::Active
            && !sandbox.checkpoint_has_in_flight_operation()
            && !sandbox.checkpoint_has_writer_hold()
            && sandbox.checkpoint_runtime() == Some(&self.plan.runtime)
            && sandbox.checkpoint_home().and_then(|home| home.attachment())
                == Some(self.plan.snapshot.home.clone())
            && sandbox
                .checkpoint_latest_epoch()
                .is_none_or(|latest| latest < self.plan.snapshot.epoch)
    }

    // formal: open — Prove retained epoch, claim and complete provider evidence precedence.
    pub fn validate(
        &self,
        sandbox: &impl BackgroundCheckpointSource<Request>,
    ) -> Result<(), SandboxModelError> {
        self.plan.snapshot.validate().map_err(|_| invalid())?;
        if self.plan.snapshot.home.request.sandbox_id != sandbox.checkpoint_sandbox_id().as_str()
            || self.plan.snapshot.epoch > sandbox.checkpoint_reserved_epoch()
            || self.plan.snapshot.capture_id
                != format!(
                    "{}-checkpoint-{}",
                    sandbox.checkpoint_sandbox_id(),
                    self.plan.snapshot.epoch
                )
            || cma_types::seconds_from_rfc3339(&self.started_at).is_none()
            || self.work.next_fence == 0
            || cma_types::seconds_from_rfc3339(&self.work.ready_at).is_none()
            || self.work.lease.as_ref().is_some_and(|lease| {
                lease.holder.trim().is_empty()
                    || lease.fence == 0
                    || lease.fence >= self.work.next_fence
                    || cma_types::seconds_from_rfc3339(&lease.expires_at).is_none()
            })
            || (self.progress.published && self.progress.cancelled)
        {
            return Err(invalid());
        }
        if self
            .plan
            .runtime
            .provision_generation
            .is_none_or(|generation| generation == 0)
        {
            return Err(invalid());
        }
        HomeSnapshotExportRequest::<Request>::validate_conversations(&self.plan.conversations)
            .map_err(|_| invalid())?;
        HomeSnapshotExportJobRequest::<Request>::validate_image(&self.plan.image)
            .map_err(|_| invalid())?;
        if let Some(snapshot) = &self.progress.snapshot {
            snapshot
                .receipt
                .validate_for(&self.plan.snapshot)
                .map_err(|_| invalid())?;
            if snapshot.ready {
                self.export_request()?;
            }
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
            if job.view.receipt != request.view
                || (job.phase == HomeSnapshotExportJobPhase::Ready
                    && job.view.bound_volume.is_none())
            {
                return Err(invalid());
            }
        }
        if let Some(uploaded) = &self.progress.uploaded {
            if self
                .progress
                .job
                .as_ref()
                .is_none_or(|job| job.phase != HomeSnapshotExportJobPhase::Ready)
            {
                return Err(invalid());
            }
            uploaded
                .validate_for(&self.export_request()?)
                .map_err(|_| invalid())?;
        }
        if self.progress.published && self.progress.uploaded.is_none() {
            return Err(invalid());
        }
        Ok(())
    }
}

// formal: open — Prove exactly one permitted progress field or an unchanged replay.
pub fn progress_successor(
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

//! Attribute contention without retaining documents, identifiers or driver text.
use std::time::Instant;

use mongodb::error::{Error, ErrorKind, WriteFailure};

use super::{ChildWriterClaim, ClaimDetail};
use crate::sandbox::sweep_failure::{note, Phase, Reason};
use layer2_core::sandbox::store::{AgentWorkClaimError, SandboxStoreError};

pub(super) const PARENT_FENCE: &str = "parent_fence";

pub(super) struct ClaimDiagnostics {
    kind: &'static str,
    pub(super) phase: &'static str,
    attempt: usize,
    started: Instant,
}

impl ClaimDiagnostics {
    pub(super) fn new(claim: &ChildWriterClaim) -> Self {
        Self {
            kind: match claim {
                ChildWriterClaim::Agent(_) => "agent",
                ChildWriterClaim::Workspace(_) => "workspace",
            },
            phase: "start",
            attempt: 0,
            started: Instant::now(),
        }
    }

    pub(super) fn attempt(&mut self, attempt: usize) {
        self.attempt = attempt;
        self.phase = "start";
    }

    pub(super) fn note_workspace(&self, reason: Reason) {
        if self.kind == "workspace" {
            let phase = if self.phase == PARENT_FENCE {
                Phase::ParentFence
            } else {
                Phase::Claim
            };
            note(phase, reason);
        }
    }

    pub(super) fn transient(&self, error: &Error) -> String {
        let code = match error.kind.as_ref() {
            ErrorKind::Command(error) => Some(error.code),
            ErrorKind::Write(WriteFailure::WriteError(error)) => Some(error.code),
            _ => None,
        };
        tracing::info!(
            child_kind = self.kind,
            phase = self.phase,
            attempt = self.attempt,
            driver_code = code,
            elapsed_ms = self.started.elapsed().as_millis() as u64,
            "Writer claim transaction definitively aborted"
        );
        // Keep the compatibility error bounded as well as telemetry.
        format!(
            "kind={} phase={} attempt={} driver_code={code:?}",
            self.kind, self.phase, self.attempt
        )
    }
}

pub(super) fn workspace_error(error: AgentWorkClaimError) -> SandboxStoreError {
    if matches!(error.detail, Some(ClaimDetail::Driver | ClaimDetail::Read)) {
        note(Phase::Claim, Reason::Driver);
    }
    error.store_error
}

use cma_operation_runner::writer::{ordinary_write, OrdinaryWrite};
use serde::{Deserialize, Serialize};

use super::SandboxModelError;

/// Finite ownership of Workspace scheduling.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceWorkLease {
    pub holder: String,
    pub fence: u64,
    pub expires_at: String,
}

/// Durable scheduling and fencing state for workspace work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceWorkState {
    /// Retained after switch-off; older strict readers cannot interpret this work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority_protocol: Option<super::store::WorkAuthorityProtocol>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prepare_recovery: Option<Box<super::WorkspacePrepareRecovery>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prepare_observations: Option<Box<super::WorkspacePrepareObservations>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution: Option<super::ProvisioningExecution>,
    #[serde(skip)]
    pub(super) op_lease: Option<super::lifecycle::ActiveOpLease>,
    pub ready_at: String,
    pub next_fence: u64,
    pub attempts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease: Option<WorkspaceWorkLease>,
}

impl WorkspaceWorkState {
    /// Return the last allocated fence, including on a terminal Workspace.
    pub fn last_fence(&self) -> Option<u64> {
        self.next_fence.checked_sub(1).filter(|fence| *fence > 0)
    }

    pub fn new(ready_at: String) -> Self {
        Self {
            authority_protocol: None,
            prepare_recovery: None,
            prepare_observations: None,
            execution: None,
            op_lease: None,
            ready_at,
            next_fence: 1,
            attempts: 0,
            lease: None,
        }
    }

    // formal: blocked — Install the exact ordinary_write selection. | Legacy Workspace work state | Only a valid holder, later expiry and available fence install the ordinary lease. | sandbox::workspace_work::tests::claim_installs_a_later_expiry_and_refuses_blank_or_exhausted_input
    pub(super) fn claim(
        &mut self,
        holder: String,
        now: &str,
        expires_at: String,
    ) -> Result<u64, SandboxModelError> {
        let (fence, next_fence) = match ordinary_write(self.next_fence, &holder, now, &expires_at) {
            OrdinaryWrite::Install { fence, next_fence } => (fence, next_fence),
            OrdinaryWrite::InvalidLease => {
                return Err(SandboxModelError::invalid_value("workspace.work.lease"))
            }
            OrdinaryWrite::Exhausted => {
                return Err(SandboxModelError::invalid_value(
                    "workspace.work.next_fence",
                ))
            }
        };
        self.next_fence = next_fence;
        self.lease = Some(WorkspaceWorkLease {
            holder,
            fence,
            expires_at,
        });
        Ok(fence)
    }

    pub fn owns(&self, holder: &str, fence: u64) -> bool {
        self.lease
            .as_ref()
            .is_some_and(|lease| lease.holder == holder && lease.fence == fence)
    }

    /// Reset scheduling at a numbered operation's admission or settlement.
    /// The Workspace status and persisted operation determine whether it is runnable.
    pub fn reset_schedule(&mut self, ready_at: String) {
        self.ready_at = ready_at;
        self.attempts = 0;
        self.lease = None;
    }

    pub fn retry(
        &mut self,
        holder: &str,
        fence: u64,
        ready_at: String,
    ) -> Result<(), SandboxModelError> {
        if !self.owns(holder, fence) {
            return Err(SandboxModelError::invalid_value("workspace.work.fence"));
        }
        self.attempts = self
            .attempts
            .checked_add(1)
            .ok_or_else(|| SandboxModelError::invalid_value("workspace.work.attempts"))?;
        self.ready_at = ready_at;
        self.lease = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claim_installs_a_later_expiry_and_refuses_blank_or_exhausted_input() {
        let mut work = WorkspaceWorkState::new("2026-01-02T00:00:00Z".into());
        let fence = work
            .claim(
                "worker".into(),
                "2026-01-02T00:00:00Z",
                "2026-01-02T00:00:01Z".into(),
            )
            .unwrap();
        assert_eq!(fence, 1);
        assert_eq!(work.next_fence, 2);
        let lease = work.lease.unwrap();
        assert_eq!(lease.holder, "worker");
        assert_eq!(lease.fence, 1);
        assert_eq!(lease.expires_at, "2026-01-02T00:00:01Z");

        let mut reversed = WorkspaceWorkState::new("2026-01-02T00:00:00Z".into());
        assert!(reversed
            .claim(
                "worker".into(),
                "2026-01-02T00:00:01Z",
                "2026-01-02T00:00:00Z".into(),
            )
            .is_err());
        assert!(reversed.lease.is_none());
        assert_eq!(reversed.next_fence, 1);

        let mut blank = WorkspaceWorkState::new("2026-01-02T00:00:00Z".into());
        assert!(blank
            .claim(
                " ".into(),
                "2026-01-02T00:00:00Z",
                "2026-01-02T00:00:01Z".into(),
            )
            .is_err());
        assert!(blank.lease.is_none());
        assert_eq!(blank.next_fence, 1);

        let mut exhausted = WorkspaceWorkState::new("2026-01-02T00:00:00Z".into());
        exhausted.next_fence = u64::MAX;
        assert!(exhausted
            .claim(
                "worker".into(),
                "2026-01-02T00:00:00Z",
                "2026-01-02T00:00:01Z".into(),
            )
            .is_err());
        assert!(exhausted.lease.is_none());
        assert_eq!(exhausted.next_fence, u64::MAX);
    }
}

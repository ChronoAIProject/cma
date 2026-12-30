use serde::{Deserialize, Serialize};

use crate::execution::ProvisioningExecution;
use crate::lease::ActiveOpLease;
use crate::store::work_lease::WorkAuthorityProtocol;
use crate::workspace_prepare_observations::WorkspacePrepareObservations;
use crate::workspace_prepare_recovery::WorkspacePrepareRecovery;
use crate::SandboxModelError;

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
    pub authority_protocol: Option<WorkAuthorityProtocol>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prepare_recovery: Option<Box<WorkspacePrepareRecovery>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prepare_observations: Option<Box<WorkspacePrepareObservations>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution: Option<ProvisioningExecution>,
    #[serde(skip)]
    op_lease: Option<ActiveOpLease>,
    pub ready_at: String,
    pub next_fence: u64,
    pub attempts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease: Option<WorkspaceWorkLease>,
}

impl WorkspaceWorkState {
    /// Return the last allocated fence, including on a terminal Workspace.
    // formal: open — Prove the last nonzero fence or its absence.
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

    // formal: no decision — Borrow the exact numbered operation projected by the store.
    pub fn operation_lease(&self) -> Option<&ActiveOpLease> {
        self.op_lease.as_ref()
    }

    // formal: no decision — Hydrate the operation lease read alongside this workspace.
    pub fn hydrate_operation_lease(&mut self, lease: Option<ActiveOpLease>) {
        self.op_lease = lease;
    }

    // formal: open — Prove exact holder and fence equality on the existing lease.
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

    // formal: open — Prove refusal precedence and preserve all other custody fields.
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

use serde::{Deserialize, Serialize};

use crate::agent_work::{last_allocated_work_fence, ordinary_work_owner_matches, ordinary_work_retry};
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
    // formal: core — Pass the original next fence to the nonzero predecessor rule. | agent_work::fence::last_allocated_work_fence
    pub fn last_fence(&self) -> Option<u64> {
        last_allocated_work_fence(self.next_fence)
    }

    // formal: no decision — Start without custody at fence 1.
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

    // formal: core — Pass the original ordinary lease holder and fence. | agent_work::fence::ordinary_work_owner_matches
    pub fn owns(&self, holder: &str, fence: u64) -> bool {
        ordinary_work_owner_matches(
            self.lease.as_ref().map(|lease| (lease.holder.as_str(), lease.fence)),
            holder,
            fence,
        )
    }

    /// Reset scheduling at a numbered operation's admission or settlement.
    /// The Workspace status and persisted operation determine whether it is runnable.
    // formal: no decision — Store the time and clear the attempts and the lease.
    pub fn reset_schedule(&mut self, ready_at: String) {
        self.ready_at = ready_at;
        self.attempts = 0;
        self.lease = None;
    }

    // formal: core — Apply the checked custody, counter and exact reschedule. | agent_work::fence::ordinary_work_retry
    pub fn retry(
        &mut self,
        holder: &str,
        fence: u64,
        ready_at: String,
    ) -> Result<(), SandboxModelError> {
        let (attempts, ready_at) = ordinary_work_retry(
            self.lease.as_ref().map(|lease| (lease.holder.as_str(), lease.fence)),
            holder,
            fence,
            self.attempts,
            ready_at,
            "workspace.work.fence",
            "workspace.work.attempts",
        )?;
        self.attempts = attempts;
        self.ready_at = ready_at;
        self.lease = None;
        Ok(())
    }
}

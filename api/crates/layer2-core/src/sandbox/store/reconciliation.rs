//! Global database authority and atomic recovery from an observed missing runtime.

use std::collections::BTreeSet;

use async_trait::async_trait;

use crate::agent_ownership::{ScopedCursor, WorkScope};
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use crate::sandbox::runtime_recovery_agents::recover_agent;
use crate::sandbox::{
    Agent, AgentLogKind, AgentStatus, RuntimeBinding, Sandbox, SandboxEventKind, SandboxStatus,
};
use crate::{seconds_from_rfc3339, SandboxId};

use super::{Page, PageRequest, SandboxStore, SandboxStoreError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxRuntimeLossRequest {
    pub sandbox_id: SandboxId,
    pub expected_revision: u64,
    pub expected_runtime: Option<RuntimeBinding>,
    pub expected_lease: Option<ActiveOpLease>,
    /// Preserve a storage-owning provider object while replacing its process.
    pub retain_runtime: bool,
    /// Set only after proof of exact whole-Sandbox native retirement finality.
    pub native_retirement_finality: bool,
    pub interruption_cause: super::super::SandboxInterruptionCause,
    pub observed_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxRuntimeLossOutcome {
    RecoveryScheduled,
    Failed,
    Superseded,
    NotEligible,
}

#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxRuntimeLossAgentMutation {
    pub expected_revision: u64,
    pub expected_last_seq: u64,
    pub agent: Agent,
    pub logs: Vec<AgentLogKind>,
}

#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxRuntimeLossMutation {
    pub expected_revision: u64,
    pub sandbox: Sandbox,
    pub recovery_image: Option<String>,
    pub agents: Vec<SandboxRuntimeLossAgentMutation>,
    pub events: Vec<SandboxEventKind>,
    pub outcome: SandboxRuntimeLossOutcome,
}

#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SandboxRuntimeLossApplication {
    Persist(Box<SandboxRuntimeLossMutation>),
    Complete(SandboxRuntimeLossOutcome),
}

pub enum ReconciliationSandbox {
    Missing,
    Quarantined,
    Present(Box<Sandbox>),
}

pub enum ReconciliationHomeReservation {
    Missing,
    Held,
    Present(Box<crate::sandbox::SandboxHome>),
}

#[async_trait]
pub trait SandboxReconciliationStore: SandboxStore {
    /// Read the owned row after checking unowned authority. Quarantine holds its
    /// provider resources even when the stored aggregate cannot be decoded.
    async fn reconciliation_sandbox(
        &self,
        id: &SandboxId,
    ) -> Result<ReconciliationSandbox, SandboxStoreError> {
        Ok(match self.get_sandbox(id).await? {
            Some(sandbox) => ReconciliationSandbox::Present(Box::new(sandbox)),
            None => ReconciliationSandbox::Missing,
        })
    }

    /// Read the exact unowned home reservation before the fresh owned Sandbox read.
    async fn unowned_home_reservation(
        &self,
        _id: &SandboxId,
    ) -> Result<ReconciliationHomeReservation, SandboxStoreError> {
        Ok(ReconciliationHomeReservation::Missing)
    }

    /// Read unowned home authority before owned authority, across atomic warm claims.
    async fn unowned_home_authority(
        &self,
        _request: &layer3_adapter::HomeVolumeRequest,
    ) -> Result<bool, SandboxStoreError> {
        Ok(false)
    }

    /// Read this before the owned Sandbox authority. A claim commits both records
    /// atomically, so an observed Claimed reservation must precede that fresh read.
    async fn unowned_runtime_authority(
        &self,
        _id: &SandboxId,
        _generation: u64,
        _runtime_id: &str,
    ) -> Result<bool, SandboxStoreError> {
        Ok(false)
    }

    /// Page global authority by stable ID. This scan is reserved for global
    /// proof and must run under the current leader claim.
    async fn sandbox_runtime_authority(
        &self,
        page: &PageRequest,
    ) -> Result<Page<Sandbox>, SandboxStoreError>;

    /// Discover retained rows in the current placement before applying the
    /// exclusive page cursor. The caller must discard cursors and candidates
    /// when the placement revision changes. A local page grants no global proof.
    async fn sandbox_runtime_authority_in(
        &self,
        _scope: &WorkScope<'_>,
        _page: &ScopedCursor<PageRequest>,
    ) -> Result<Page<Sandbox>, SandboxStoreError> {
        Err(SandboxStoreError::Unavailable(
            "scoped runtime authority is unavailable".into(),
        ))
    }

    async fn sandbox_maintenance_candidates_in(
        &self,
        scope: &WorkScope<'_>,
        page: &ScopedCursor<PageRequest>,
    ) -> Result<Page<SandboxId>, SandboxStoreError> {
        let page = self.sandbox_runtime_authority_in(scope, page).await?;
        Ok(Page {
            items: page.items.into_iter().map(|sandbox| sandbox.id).collect(),
            next: page.next,
        })
    }

    /// Verify a durably admitted operation before notifying its executor.
    async fn has_due_sandbox_operation(
        &self,
        _scope: &WorkScope<'_>,
        _id: &SandboxId,
    ) -> Result<bool, SandboxStoreError> {
        Ok(false)
    }

    /// Wake the scheduler that acquires and executes the fenced operation.
    fn wake_sandbox_executor(&self) {}

    /// Admit a successor for a settled automatic Revive whose replacement boot was lost.
    async fn recover_lost_revive(
        &self,
        _sandbox: &Sandbox,
        _scope: &WorkScope<'_>,
    ) -> Result<bool, SandboxStoreError> {
        Ok(false)
    }

    async fn claim_global_reconciliation(
        &self,
        _namespace: &str,
        _scope: &WorkScope<'_>,
    ) -> Result<Option<u64>, SandboxStoreError> {
        Ok(None)
    }

    async fn confirm_global_reconciliation(
        &self,
        _namespace: &str,
        _scope: &WorkScope<'_>,
        _fence: u64,
    ) -> Result<bool, SandboxStoreError> {
        Ok(false)
    }

    /// Fence the observed Sandbox revision and runtime, read every Agent and exact
    /// log head, and atomically publish recovery plus the resulting logs/events.
    async fn recover_runtime_loss(
        &self,
        request: SandboxRuntimeLossRequest,
    ) -> Result<SandboxRuntimeLossOutcome, SandboxStoreError>;

    /// Recover one binding during startup, where a store may contain a verified
    /// Sandbox event history defect before the shared startup barrier.
    async fn recover_startup_runtime_loss(
        &self,
        request: SandboxRuntimeLossRequest,
    ) -> Result<SandboxRuntimeLossOutcome, SandboxStoreError> {
        self.recover_runtime_loss(request).await
    }
}

#[doc(hidden)]
pub fn validate_sandbox_runtime_loss_request(
    request: &SandboxRuntimeLossRequest,
) -> Result<(), SandboxStoreError> {
    if request.sandbox_id.as_str().trim().is_empty()
        || request.expected_revision == 0
        || seconds_from_rfc3339(&request.observed_at).is_none()
        || request.expected_runtime.as_ref().is_some_and(|runtime| {
            runtime.runtime_id.trim().is_empty()
                || runtime.runtime_version.trim().is_empty()
                || seconds_from_rfc3339(&runtime.bound_at).is_none()
        })
    {
        return Err(SandboxStoreError::InvalidTransaction(
            "runtime-loss recovery request is invalid",
        ));
    }
    Ok(())
}

/// The adapter supplies the complete Agent set and independently observed log heads.
#[doc(hidden)]
pub fn apply_sandbox_runtime_loss(
    current: &Sandbox,
    agents: &[(Agent, u64)],
    request: &SandboxRuntimeLossRequest,
) -> Result<SandboxRuntimeLossApplication, SandboxStoreError> {
    if let Some(outcome) = precheck_sandbox_runtime_loss(current, request)? {
        return Ok(SandboxRuntimeLossApplication::Complete(outcome));
    }
    let mut ids = BTreeSet::new();
    let mut changes = Vec::new();
    let mut events = Vec::new();
    for (agent, log_head) in agents {
        validate_agent_identity(current, agent, &mut ids)?;
        if agent.conversation.last_seq != *log_head {
            return Err(SandboxStoreError::SequenceConflict);
        }
        if let Some(outcome) = precheck_agent_recovery(current, agent, request)? {
            return Ok(SandboxRuntimeLossApplication::Complete(outcome));
        }
        if !agent.status.is_live() && agent.status != AgentStatus::Stopping {
            continue;
        }
        let (next, logs) = recover_agent(
            current,
            agent,
            &request.observed_at,
            request.native_retirement_finality,
        )
        .map_err(|error| corrupt(&error.to_string()))?;
        if next.status != agent.status {
            events.push(SandboxEventKind::AgentStatusChanged {
                agent_id: agent.id.clone(),
                from: agent.status,
                to: next.status,
            });
        }
        changes.push(SandboxRuntimeLossAgentMutation {
            expected_revision: agent.revision,
            expected_last_seq: *log_head,
            agent: next,
            logs,
        });
    }
    changes.sort_by(|left, right| left.agent.id.cmp(&right.agent.id));
    let recovered = changes
        .iter()
        .map(|change| change.agent.clone())
        .collect::<Vec<_>>();
    let mut sandbox = current.clone();
    sandbox
        .recover_runtime_loss_with_cause(
            &recovered,
            request.retain_runtime,
            request.interruption_cause,
            request.observed_at.clone(),
        )
        .map_err(|error| corrupt(&error.to_string()))?;
    // Native loss recovery admits a replacement incarnation on the retained
    // Home. Reserve its generation at admission, before any provider effect.
    if sandbox.status == SandboxStatus::Reviving
        && request.retain_runtime
        && sandbox.lifecycle.suspended_runtime.is_some()
        && sandbox
            .lifecycle
            .home
            .as_ref()
            .is_some_and(|home| home.retained_native_claim().is_some())
    {
        sandbox.lifecycle.runtime_generation_high_water =
            crate::sandbox::next_replacement_runtime_generation(
                sandbox.lifecycle.runtime_generation_high_water,
                &recovered,
            )
            .map_err(|error| corrupt(&error.to_string()))?;
    }
    if sandbox.status != current.status {
        events.push(SandboxEventKind::StatusChanged {
            from: current.status,
            to: sandbox.status,
        });
    }
    let outcome = if sandbox.status == SandboxStatus::Failed {
        events.push(SandboxEventKind::Failed {
            failure: sandbox
                .failure
                .clone()
                .expect("failed Sandbox has a failure"),
        });
        SandboxRuntimeLossOutcome::Failed
    } else {
        SandboxRuntimeLossOutcome::RecoveryScheduled
    };
    let recovery_image = if sandbox.lifecycle.suspended_runtime.is_none()
        && sandbox.status == SandboxStatus::Reviving
        && sandbox
            .operation_lease()
            .is_some_and(|lease| lease.op_kind == MajorOpKind::ReviveSandbox)
    {
        current
            .runtime
            .as_ref()
            .map(|binding| binding.runtime_version.clone())
    } else {
        None
    };
    Ok(SandboxRuntimeLossApplication::Persist(Box::new(
        SandboxRuntimeLossMutation {
            expected_revision: current.revision,
            sandbox,
            recovery_image,
            agents: changes,
            events,
            outcome,
        },
    )))
}

fn corrupt(detail: &str) -> SandboxStoreError {
    SandboxStoreError::Corrupt(detail.into())
}

/// Row-only rejection before adapters read any Agent history.
#[doc(hidden)]
pub fn precheck_sandbox_runtime_loss(
    current: &Sandbox,
    request: &SandboxRuntimeLossRequest,
) -> Result<Option<SandboxRuntimeLossOutcome>, SandboxStoreError> {
    validate_sandbox_runtime_loss_request(request)?;
    if current.id != request.sandbox_id {
        return Err(corrupt("stored Sandbox key disagrees with its identity"));
    }
    current
        .validate()
        .map_err(|error| corrupt(&error.to_string()))?;
    if current.revision != request.expected_revision
        || current.runtime != request.expected_runtime
        || current.operation_lease() != request.expected_lease.as_ref()
    {
        return Ok(Some(SandboxRuntimeLossOutcome::Superseded));
    }
    if request.native_retirement_finality
        && (!has_retirement_custody(current)
            || request.retain_runtime
            || current
                .runtime
                .as_ref()
                .is_none_or(|binding| !binding.runtime_id.starts_with("agent-sandbox:")))
    {
        return Ok(Some(SandboxRuntimeLossOutcome::NotEligible));
    }
    if !current.requires_runtime_loss_recovery()
        || seconds_from_rfc3339(&current.updated_at)
            .is_none_or(|at| Some(at) > seconds_from_rfc3339(&request.observed_at))
    {
        return Ok(Some(SandboxRuntimeLossOutcome::NotEligible));
    }
    Ok(None)
}

/// Complete Agent membership still comes from the same transaction snapshot.
#[doc(hidden)]
pub fn precheck_runtime_loss_agents<'a>(
    current: &Sandbox,
    agents: impl IntoIterator<Item = &'a Agent>,
    request: &SandboxRuntimeLossRequest,
) -> Result<Option<SandboxRuntimeLossOutcome>, SandboxStoreError> {
    let mut ids = BTreeSet::new();
    for agent in agents {
        validate_agent_identity(current, agent, &mut ids)?;
        if let Some(outcome) = precheck_agent_recovery(current, agent, request)? {
            return Ok(Some(outcome));
        }
    }
    Ok(None)
}

fn validate_agent_identity<'a>(
    current: &Sandbox,
    agent: &'a Agent,
    ids: &mut BTreeSet<&'a crate::AgentId>,
) -> Result<(), SandboxStoreError> {
    if agent.sandbox_id != current.id
        || agent.owner != current.owner
        || agent.revision == 0
        || agent.work.next_fence == 0
        || !ids.insert(&agent.id)
    {
        return Err(corrupt("stored Agent identity is invalid"));
    }
    Ok(())
}

#[doc(hidden)]
pub fn is_native_retirement_sandbox(sandbox: &Sandbox) -> bool {
    sandbox
        .runtime
        .as_ref()
        .is_some_and(|binding| binding.runtime_id.starts_with("agent-sandbox:"))
        || sandbox
            .lifecycle
            .suspended_runtime
            .as_deref()
            .is_some_and(|binding| binding.runtime_id.starts_with("agent-sandbox:"))
        || sandbox
            .lifecycle
            .home
            .as_ref()
            .is_some_and(|home| home.request.policy.is_native_vct())
}

fn non_native_retirement_restart_eligible(
    sandbox: &Sandbox,
    request: &SandboxRuntimeLossRequest,
) -> bool {
    has_retirement_custody(sandbox)
        && !request.native_retirement_finality
        && !request.retain_runtime
        && !is_native_retirement_sandbox(sandbox)
        && sandbox.lifecycle.suspended_runtime.is_none()
        && sandbox.runtime.as_ref().is_some_and(|binding| {
            binding.boot_id.is_some()
                && binding
                    .provision_generation
                    .is_some_and(|generation| generation > 0)
        })
}

fn has_retirement_custody(sandbox: &Sandbox) -> bool {
    sandbox.status == SandboxStatus::Retiring
        && sandbox
            .operation_lease()
            .is_some_and(|lease| lease.op_kind == MajorOpKind::RetireSandbox)
}

fn precheck_agent_recovery(
    sandbox: &Sandbox,
    agent: &Agent,
    request: &SandboxRuntimeLossRequest,
) -> Result<Option<SandboxRuntimeLossOutcome>, SandboxStoreError> {
    if sandbox.status == SandboxStatus::Retiring {
        if agent.status == AgentStatus::Restarting
            && !request.native_retirement_finality
            && !non_native_retirement_restart_eligible(sandbox, request)
        {
            return Ok(Some(SandboxRuntimeLossOutcome::NotEligible));
        }
        if !retirement_debt_is_local(agent) {
            return Ok(Some(SandboxRuntimeLossOutcome::NotEligible));
        }
    }
    let updated_at = seconds_from_rfc3339(&agent.updated_at)
        .ok_or_else(|| corrupt("stored Agent update time is invalid"))?;
    Ok(
        (Some(updated_at) > seconds_from_rfc3339(&request.observed_at))
            .then_some(SandboxRuntimeLossOutcome::NotEligible),
    )
}

#[cfg(test)]
#[path = "reconciliation_tests.rs"]
mod tests;

/// Physical runtime/home deletion cannot settle unknown external obligations.
/// Keep this check in the aggregate transaction as well as before provider I/O.
#[doc(hidden)]
pub fn retirement_debt_is_local(agent: &Agent) -> bool {
    agent
        .work
        .cleanup_debt
        .iter()
        .all(|debt| debt.is_retirement_local())
}

//! The claimed startup that a rollback may end, and the rows it may still write.
use cma_kit_mongo::{record_bson, signed};
use cma_operation_runner::fenced_timeout::OperationContext;
use layer2_core::{
    sandbox::{
        agent_io::AdmissionReceipt,
        lifecycle::{ActiveOpLease, OpExecPhase},
        store::AgentStartupClaim,
        Agent, Sandbox, Workspace, Worktree,
    },
    AgentId,
};
use mongodb::bson::{doc, serialize_to_document, Bson, Document};

use super::{
    application::{ParentHold, ReadParents},
    claim_rules::{
        lease_clock, parents_admit, startup_claim_matches, ClaimedAgent, ClaimedParents,
        ClaimedRuntime, LeaseClock, StartupParents,
    },
    notice::evidence::startup_revision_filter,
    projection::classification::{invalid, ApplyError},
};
use crate::agent_log_segments::transaction_scope::TransactionScope;

/// The parent rows of a starting Agent, with the fences that guard them.
pub struct StartupHierarchy {
    pub sandbox: Sandbox,
    pub sandbox_fence: Option<u64>,
    pub workspace: Workspace,
    pub workspace_fence: Option<u64>,
    pub worktree: Worktree,
}

/// The durable first command of a startup, with its hold and whether it still waits.
pub struct StartupCommandWitness {
    pub receipt: Option<AdmissionReceipt>,
    pub hold: Option<String>,
    pub pending: bool,
}

/// One claimed startup, the operation that ends it, and whether that operation is still current.
#[derive(Clone, Copy)]
pub struct StartupCustody<'a> {
    pub claim: &'a AgentStartupClaim,
    pub context: &'a OperationContext,
    pub scope_is_current: &'a (dyn Fn() -> bool + Sync),
}

impl StartupCustody<'_> {
    // formal: core — Match the claim with its operation while that operation rolls back. | agent_log_segments::startup_failure::claim_rules::startup_claim_matches
    pub fn matches_claim(&self) -> bool {
        self.matches_claim_in_phase(OpExecPhase::FencingRollback)
    }

    // formal: core — Match lease, rows, receiver and Agent slot of the claim with its operation. | ActiveOpLease and typed identities | Set only the phase of the claimed lease before both leases are compared. | agent_log_segments::startup_failure::claim_rules::startup_claim_matches
    pub fn matches_claim_in_phase(&self, phase: OpExecPhase) -> bool {
        let Self { claim, context, .. } = self;
        let mut lease = claim.lease.clone();
        lease.phase = phase;
        let runtime = claim.sandbox.runtime.as_ref();
        startup_claim_matches(
            (&lease, &context.lease),
            &ClaimedAgent {
                id: claim.agent.id.as_str(),
                status: claim.agent.status,
                sandbox: claim.agent.sandbox_id.as_str(),
                workspace: claim.agent.workspace_id.as_str(),
                worktree: claim.agent.worktree_id.as_str(),
            },
            &ClaimedParents {
                sandbox: claim.sandbox.id.as_str(),
                workspace: claim.workspace.id.as_str(),
                worktree: claim.worktree.id.as_str(),
                worktree_agent: claim.worktree.agent_id.as_ref().map(AgentId::as_str),
            },
            runtime.map(|binding| ClaimedRuntime {
                id: binding.runtime_id.as_str(),
                boot: binding.boot_id.as_deref(),
                generation: binding.provision_generation,
            }),
            claim.receiver_epoch,
            &context.receiver_claim(),
            <ActiveOpLease as PartialEq>::eq,
        )
    }

    // formal: core — Select the live claimed Agent at its claimed revision or right after its own notice. | BSON and MongoDB query | The revision condition is added beside the lease condition. | agent_log_segments::startup_failure::notice::evidence::rules::notice_numbers
    pub fn live_filter(&self) -> Result<Document, ApplyError> {
        let mut filter = self.lease_filter()?;
        filter.insert(
            "$and",
            vec![doc! {"$or": startup_revision_filter(self.claim)?}],
        );
        Ok(filter)
    }

    // formal: core — Select the starting Agent only below its parents, with this lease, before the clock of its phase. | BSON and MongoDB query | An operation without an admitted fence selects only a row without one. | agent_log_segments::startup_failure::claim_rules::lease_clock
    pub fn lease_filter(&self) -> Result<Document, ApplyError> {
        let claim = self.claim;
        let lease = &self.context.lease;
        let mut stored = serialize_to_document(lease).map_err(invalid)?;
        let phase = stored
            .remove("phase")
            .ok_or_else(|| invalid("Agent lease has no phase"))?;
        let origin = stored
            .remove("admitted_fence")
            .unwrap_or_else(|| Bson::Document(doc! {"$exists": false}));
        let now = doc! {"$toLong": "$$NOW"};
        let mut clock = vec![doc! {"$gt": ["$op_lease.lease_until_ms", &now]}];
        match lease_clock(lease.phase) {
            LeaseClock::Live => {}
            LeaseClock::LiveBeforeDeadline => {
                clock.push(doc! {"$lt": [&now, "$op_lease.deadline_at_ms"]});
            }
        }
        Ok(doc! {
            "_id": claim.agent.id.as_str(),
            "owner": claim.agent.owner.as_str(),
            "status": "starting",
            "sandbox_id": claim.sandbox.id.as_str(),
            "workspace_id": claim.workspace.id.as_str(),
            "worktree_id": claim.worktree.id.as_str(),
            "op_lease.op_id": &lease.op_id,
            "op_lease.op_kind": "start_agent",
            "op_lease.op_fence": signed(lease.op_fence, "Agent fence").map_err(invalid)?,
            "op_lease.admitted_fence": origin,
            "op_lease.owner_member": &lease.owner_member,
            "op_lease.phase": phase,
            "op_lease.deadline_at_ms": lease.deadline_at_ms,
            "startup_receiver_epoch": record_bson(&claim.receiver_epoch).map_err(invalid)?,
            "$expr": {"$and": clock},
        })
    }

    // formal: core — Compare the stored parents with the claimed ones while the operation is current. | Typed parent records | Each comparison is the equality of its own type. The caller compares the Workspace. | agent_log_segments::startup_failure::claim_rules::parents_admit
    fn parents_unchanged(
        &self,
        held: &StartupHierarchy,
        same_workspace: impl FnOnce(&Workspace, &Workspace) -> bool,
    ) -> bool {
        let claim = self.claim;
        let current = (self.scope_is_current)();
        parents_admit(
            &StartupParents {
                sandbox_fence: held.sandbox_fence,
                workspace_fence: held.workspace_fence,
                runtime: &held.sandbox.runtime,
                home: &held.sandbox.lifecycle.home,
                workspace: &held.workspace,
                worktree: &held.worktree,
            },
            &StartupParents {
                sandbox_fence: claim.sandbox_fence,
                workspace_fence: claim.workspace_fence,
                runtime: &claim.sandbox.runtime,
                home: &claim.sandbox.lifecycle.home,
                workspace: &claim.workspace,
                worktree: &claim.worktree,
            },
            (
                |held, claimed| held == claimed,
                |held, claimed| held == claimed,
                same_workspace,
                |held, claimed| held == claimed,
            ),
            || current,
        )
    }

    // formal: core — Read the claimed parents and compare them without a write. | MongoDB driver | An Agent without its parents has changed. | agent_log_segments::startup_failure::claim_rules::parents_admit
    pub async fn hierarchy_unchanged<S>(
        &self,
        store: &S,
        read_parents: ReadParents<S>,
        scope: &mut TransactionScope<'_>,
        agent: &Agent,
    ) -> Result<bool, ApplyError> {
        let held = read_parents(store, agent, scope.session()).await?;
        Ok(held.is_some_and(|held| self.parents_unchanged(&held, Workspace::eq)))
    }

    // formal: core — Keep the claimed parents unchanged until the transaction ends. | MongoDB driver | The receiver is fenced before the parents, and either refusal leaves the startup unpublished. | agent_log_segments::startup_failure::claim_rules::parents_admit
    pub async fn pin_hierarchy<S>(
        &self,
        store: &S,
        parents: &ParentHold<S>,
        scope: &mut TransactionScope<'_>,
        agent: &Agent,
    ) -> Result<bool, ApplyError> {
        let held = self
            .pin_parents(store, parents, scope, agent, Workspace::eq)
            .await?;
        Ok(held.is_some())
    }

    // formal: core — Keep the parents unchanged and return them. | MongoDB driver | The caller compares the Workspace. The receiver is fenced before the parents. | agent_log_segments::startup_failure::claim_rules::parents_admit
    pub(super) async fn pin_parents<S>(
        &self,
        store: &S,
        parents: &ParentHold<S>,
        scope: &mut TransactionScope<'_>,
        agent: &Agent,
        same_workspace: impl FnOnce(&Workspace, &Workspace) -> bool,
    ) -> Result<Option<StartupHierarchy>, ApplyError> {
        let Some(held) = (parents.read)(store, agent, scope.session()).await? else {
            return Ok(None);
        };
        if !self.parents_unchanged(&held, same_workspace) {
            return Ok(None);
        }
        let member = &self.context.lease.owner_member;
        let epoch = self.claim.receiver_epoch;
        let fence_receiver = parents.fence_receiver;
        let pinned = fence_receiver(store, &agent.id, member, epoch, scope.session()).await?
            && (parents.pin)(store, &held, scope.session()).await?;
        Ok(pinned.then_some(held))
    }
}

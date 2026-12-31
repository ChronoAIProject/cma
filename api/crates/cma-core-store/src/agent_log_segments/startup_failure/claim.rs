//! The claimed startup that a rollback may end, and the rows it may still write.
use cma_kit_mongo::{record_bson, signed};
use cma_operation_runner::fenced_timeout::OperationContext;
use layer2_core::sandbox::{
    agent_io::{AdmissionReceipt, CommandFailure, TriggerFirstMessageBinding},
    lifecycle::{ActiveOpLease, OpExecPhase},
    store::{AgentStartupClaim, SandboxStoreError},
    Agent, AgentLogEntry, ResolvedAgentSkill, Sandbox, SandboxEvent, SandboxEventKind, Workspace,
    Worktree,
};
use layer2_core::{profiles::SkillRef, AgentId, SandboxId};
use mongodb::{
    bson::{doc, serialize_to_document, Bson, Document},
    ClientSession, Collection,
};
use std::future::Future;

use super::{
    claim_rules::{
        lease_clock, parents_admit, startup_claim_matches, ClaimedAgent, ClaimedParents,
        ClaimedRuntime, LeaseClock, StartupParents,
    },
    notice::evidence::startup_revision_filter,
    projection::classification::{invalid, ApplyError},
};
use crate::{
    agent_commands::ApplyError as CommandApplyError,
    agent_log_segments::{transaction_scope::TransactionScope, TransactionLogError},
    agent_log_storage::{legacy_proof::LegacyProofStore, summary::LogSummary},
    guarded::GuardedWriteError,
    sandbox_storage::{event_append::EventAppendError, sandbox_records::SandboxRowSchema},
};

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

/// What the end of a startup asks of its application besides the Agent log.
pub trait StartupStore: LegacyProofStore {
    /// The field that names the last settled operation of an Agent.
    const SETTLED_OPERATION: &'static str;

    /// The stored versions of a Sandbox row.
    const SANDBOX_ROWS: SandboxRowSchema;

    /// The application's rule for the skills that a startup may use.
    fn check_skill_selection(
        selected: &[SkillRef],
        resolved: &[ResolvedAgentSkill],
    ) -> Result<(), String>;

    fn sandboxes(&self) -> &Collection<Document>;
    fn worktrees(&self) -> &Collection<Document>;
    fn sandbox_events(&self) -> &Collection<Document>;

    /// Read every row of a log without segments. Damage is reported and not quarantined.
    fn complete_log<'a>(
        &'a self,
        agent: &'a Agent,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<(LogSummary, Vec<AgentLogEntry>), TransactionLogError>> + Send + 'a;

    /// Append one event of the Sandbox with the usage that follows from it.
    fn append_event<'a>(
        &'a self,
        session: &'a mut ClientSession,
        sandbox: &'a SandboxId,
        at: String,
        kind: SandboxEventKind,
    ) -> impl Future<Output = Result<SandboxEvent, EventAppendError>> + Send + 'a;

    /// Meter a Sandbox after its lifecycle write.
    fn record_saved<'a>(
        &'a self,
        session: &'a mut ClientSession,
        sandbox: &'a Sandbox,
        expected_revision: u64,
    ) -> impl Future<Output = Result<(), EventAppendError>> + Send + 'a;

    /// Read the permanent Trigger binding of the first message.
    fn first_message_binding<'a>(
        &'a self,
        agent: &'a Agent,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<Option<TriggerFirstMessageBinding>, SandboxStoreError>> + Send + 'a;

    /// Compare the durable first command with the failure that this startup gave it.
    fn failed_command_matches<'a>(
        &'a self,
        session: &'a mut ClientSession,
        startup: &'a Document,
        fence: u64,
        command: &'a AdmissionReceipt,
        hold: Option<&'a str>,
        failure: &'a CommandFailure,
    ) -> impl Future<Output = Result<bool, CommandApplyError>> + Send + 'a;

    /// Read the live parents of this Agent on the caller's session.
    fn startup_hierarchy<'a>(
        &'a self,
        agent: &'a Agent,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<Option<StartupHierarchy>, GuardedWriteError>> + Send + 'a;

    /// Read the parents of this Agent, also below a Workspace of another owner.
    fn found_hierarchy<'a>(
        &'a self,
        agent: &'a Agent,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<Option<StartupHierarchy>, GuardedWriteError>> + Send + 'a;

    /// Keep the receiver of this Agent with its member until the transaction ends.
    fn fence_startup_receiver<'a>(
        &'a self,
        agent: &'a AgentId,
        member: &'a str,
        epoch: Option<u64>,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<bool, GuardedWriteError>> + Send + 'a;

    /// Keep the parents unchanged until the transaction ends.
    fn pin_startup_hierarchy<'a>(
        &'a self,
        hierarchy: &'a StartupHierarchy,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<bool, GuardedWriteError>> + Send + 'a;

    /// Read the durable first command that the row of this Agent names.
    fn startup_command<'a>(
        &'a self,
        row: &'a Document,
        agent: &'a Agent,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<StartupCommandWitness, GuardedWriteError>> + Send + 'a;

    /// Fail the original first command of this startup.
    fn settle_startup_failure<'a>(
        &'a self,
        session: &'a mut ClientSession,
        fence: u64,
        command: &'a AdmissionReceipt,
        hold: Option<&'a str>,
        failure: &'a CommandFailure,
    ) -> impl Future<Output = Result<(), CommandApplyError>> + Send + 'a;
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
            self.scope_is_current,
        )
    }

    // formal: core — Read the claimed parents and compare them without a write. | MongoDB driver | An Agent without its parents has changed. | agent_log_segments::startup_failure::claim_rules::parents_admit
    pub async fn hierarchy_unchanged(
        &self,
        store: &impl StartupStore,
        scope: &mut TransactionScope<'_>,
        agent: &Agent,
    ) -> Result<bool, ApplyError> {
        let held = store.startup_hierarchy(agent, scope.session()).await?;
        Ok(held.is_some_and(|held| self.parents_unchanged(&held, Workspace::eq)))
    }

    // formal: core — Keep the claimed parents unchanged until the transaction ends. | MongoDB driver | The receiver is fenced before the parents, and either refusal leaves the startup unpublished. | agent_log_segments::startup_failure::claim_rules::parents_admit
    pub async fn pin_hierarchy(
        &self,
        store: &impl StartupStore,
        scope: &mut TransactionScope<'_>,
        agent: &Agent,
    ) -> Result<bool, ApplyError> {
        let held = self.pin_parents(store, scope, agent, Workspace::eq).await?;
        Ok(held.is_some())
    }

    // formal: core — Keep the parents unchanged and return them. | MongoDB driver | The caller compares the Workspace. The receiver is fenced before the parents. | agent_log_segments::startup_failure::claim_rules::parents_admit
    pub(super) async fn pin_parents(
        &self,
        store: &impl StartupStore,
        scope: &mut TransactionScope<'_>,
        agent: &Agent,
        same_workspace: impl FnOnce(&Workspace, &Workspace) -> bool,
    ) -> Result<Option<StartupHierarchy>, ApplyError> {
        let Some(held) = store.startup_hierarchy(agent, scope.session()).await? else {
            return Ok(None);
        };
        if !self.parents_unchanged(&held, same_workspace) {
            return Ok(None);
        }
        let member = &self.context.lease.owner_member;
        let epoch = self.claim.receiver_epoch;
        let pinned = store
            .fence_startup_receiver(&agent.id, member, epoch, scope.session())
            .await?
            && store.pin_startup_hierarchy(&held, scope.session()).await?;
        Ok(pinned.then_some(held))
    }
}

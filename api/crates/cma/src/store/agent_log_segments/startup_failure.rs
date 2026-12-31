//! Publish a failed Agent startup from exact receiver evidence.
use std::sync::Arc;

use cma_core_store::guarded::{transition_with_fence_where, TransitionOutcome};
use layer2_core::profiles::SkillRef;
use layer2_core::sandbox::agent_io::{
    AdmissionReceipt, CommandFailure, TriggerFirstMessageBinding,
};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{AgentStartupClaim, SandboxStoreError};
use layer2_core::sandbox::{
    Agent, AgentLogEntry, AgentStatus, ResolvedAgentSkill, SandboxEvent, SandboxEventKind,
};
use mongodb::bson::{doc, Bson, Document};
use mongodb::Collection;

use super::transaction_scope::TransactionScope;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext, RollbackCause};
use crate::store::agent_commands::ApplyError as CommandApplyError;
use crate::store::agent_failure_pacing::ownership::SETTLED_OPERATION;
use crate::store::agent_log_integrity::{
    scan_complete_log_with_policy, IntegrityFailurePolicy, LogSummary, TransactionLogError,
};
use crate::store::agent_log_telemetry::ScanCaller;
use crate::store::agent_ownership::admission::{store_deadline, AdmittedOpenError};
use crate::store::agent_worker_transaction::prepared_open_ready::read_startup_hierarchy;
use crate::store::agent_worker_transaction::{
    fence_startup_receiver, pin_startup_hierarchy, startup_hierarchy,
};
use crate::store::agents::read_agent;
use crate::store::sandbox_events::{append_in_transaction, TransactionEventError};
use crate::store::sandbox_mongo::signed;
use crate::store::startup_open::StartupRollbackProof;
use crate::store::transaction_terminal::{AdmittedTransaction, GuardedSession, QuarantineCapacity};
use crate::store::MongoSandboxStore;
use cma_core_store::agent_log_segments::startup_failure::attempt::StartupSessions;
use cma_core_store::agent_log_segments::startup_failure::claim::{
    StartupCommandWitness, StartupCustody, StartupHierarchy, StartupStore,
};
use cma_core_store::agent_log_segments::startup_failure::notice::evidence;
use cma_core_store::agent_log_segments::startup_failure::reservation::ReservedPurge;
use cma_core_store::agent_log_segments::startup_failure::worktree_refusal::FailedStartup;
use cma_core_store::guarded::GuardedWriteError;
use cma_core_store::sandbox_storage::sandbox_records::SandboxRowSchema;
use layer3_adapter::wire::v4::OpenAgentSignInNotice;
use tokio::time::Instant;

mod parent;
pub(crate) use cma_core_store::agent_log_segments::startup_failure::notice::evidence::startup_revision_filter;
pub(in crate::store) use cma_core_store::agent_log_segments::startup_failure::notice::publication::record_sign_in_complete;
#[cfg(test)]
pub(crate) use parent::bootstrap_failure;
pub(in crate::store) use parent::fail_bootstrap;
pub(in crate::store) use worktree_refusal::hydrate_purged_first_message;
mod projection;
#[cfg(test)]
pub(crate) mod tests;
mod worktree_refusal;
#[cfg(test)]
use cma_core_store::agent_log_segments::startup_failure::projection::binding;
use projection::{invalid, ApplyError, FailedProjection, WITNESS};

pub(crate) struct MongoAgentStartupCustody {
    store: Arc<MongoSandboxStore>,
    #[cfg(test)]
    deadline_override: Option<std::time::Duration>,
}

impl MongoAgentStartupCustody {
    pub(crate) fn new(store: Arc<MongoSandboxStore>) -> Self {
        Self {
            store,
            #[cfg(test)]
            deadline_override: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_deadline_for_test(mut self, duration: std::time::Duration) -> Self {
        self.deadline_override = Some(duration);
        self
    }

    pub(super) fn deadline(&self) -> Instant {
        #[cfg(test)]
        if let Some(duration) = self.deadline_override {
            return Instant::now() + duration;
        }
        store_deadline()
    }
}

/// Compare the stored Agent with the claimed one under the application's skill policy.
pub(in crate::store) fn matches_startup_record(
    row: &Document,
    current: &Agent,
    claim: &AgentStartupClaim,
) -> Result<bool, SandboxStoreError> {
    evidence::matches_startup_record(
        row,
        current,
        claim,
        crate::sandbox::validate_skill_selection,
    )
}

impl StartupStore for MongoSandboxStore {
    const SETTLED_OPERATION: &'static str = SETTLED_OPERATION;
    const SANDBOX_ROWS: SandboxRowSchema = crate::store::sandboxes::SCHEMA;

    fn check_skill_selection(
        selected: &[SkillRef],
        resolved: &[ResolvedAgentSkill],
    ) -> Result<(), String> {
        crate::sandbox::validate_skill_selection(selected, resolved)
            .map_err(|error| error.to_string())
    }

    fn sandboxes(&self) -> &Collection<Document> {
        &self.sandboxes
    }

    fn worktrees(&self) -> &Collection<Document> {
        &self.worktrees
    }

    fn sandbox_events(&self) -> &Collection<Document> {
        &self.sandbox_events
    }

    async fn complete_log<'a>(
        &'a self,
        agent: &'a Agent,
        session: &'a mut mongodb::ClientSession,
    ) -> Result<(LogSummary, Vec<AgentLogEntry>), TransactionLogError> {
        let mut entries = Vec::new();
        let summary = scan_complete_log_with_policy(
            ScanCaller::Other,
            self,
            &agent.id,
            agent.conversation.last_seq,
            session,
            IntegrityFailurePolicy::ReportOnly,
            |entry| {
                entries.push(entry);
                Ok(())
            },
        )
        .await?;
        Ok((summary, entries))
    }

    async fn append_event<'a>(
        &'a self,
        session: &'a mut mongodb::ClientSession,
        sandbox: &'a layer2_core::SandboxId,
        at: String,
        kind: SandboxEventKind,
    ) -> Result<SandboxEvent, TransactionEventError> {
        append_in_transaction(self, session, sandbox, at, kind).await
    }

    async fn record_saved<'a>(
        &'a self,
        session: &'a mut mongodb::ClientSession,
        sandbox: &'a layer2_core::sandbox::Sandbox,
        expected_revision: u64,
    ) -> Result<(), TransactionEventError> {
        crate::store::sandbox_usage::save::record_saved(self, session, sandbox, expected_revision)
            .await
    }

    async fn first_message_binding<'a>(
        &'a self,
        agent: &'a Agent,
        session: &'a mut mongodb::ClientSession,
    ) -> Result<Option<TriggerFirstMessageBinding>, SandboxStoreError> {
        crate::store::trigger_first_messages::require_receipt(self, agent, session).await
    }

    async fn failed_command_matches<'a>(
        &'a self,
        session: &'a mut mongodb::ClientSession,
        startup: &'a Document,
        fence: u64,
        command: &'a AdmissionReceipt,
        hold: Option<&'a str>,
        failure: &'a CommandFailure,
    ) -> Result<bool, CommandApplyError> {
        self.startup_failure_matches(session, startup, fence, command, hold, failure)
            .await
    }

    async fn startup_hierarchy<'a>(
        &'a self,
        agent: &'a Agent,
        session: &'a mut mongodb::ClientSession,
    ) -> Result<Option<StartupHierarchy>, GuardedWriteError> {
        startup_hierarchy(self, agent, session).await
    }

    async fn found_hierarchy<'a>(
        &'a self,
        agent: &'a Agent,
        session: &'a mut mongodb::ClientSession,
    ) -> Result<Option<StartupHierarchy>, GuardedWriteError> {
        read_startup_hierarchy(self, agent, session).await
    }

    async fn fence_startup_receiver<'a>(
        &'a self,
        agent: &'a layer2_core::AgentId,
        member: &'a str,
        epoch: Option<u64>,
        session: &'a mut mongodb::ClientSession,
    ) -> Result<bool, GuardedWriteError> {
        fence_startup_receiver(self, agent, member, epoch, session).await
    }

    async fn pin_startup_hierarchy<'a>(
        &'a self,
        hierarchy: &'a StartupHierarchy,
        session: &'a mut mongodb::ClientSession,
    ) -> Result<bool, GuardedWriteError> {
        pin_startup_hierarchy(self, hierarchy, session).await
    }

    async fn startup_command<'a>(
        &'a self,
        row: &'a Document,
        agent: &'a Agent,
        session: &'a mut mongodb::ClientSession,
    ) -> Result<StartupCommandWitness, GuardedWriteError> {
        super::admission::first_message::command_witness(self, row, agent, session).await
    }

    async fn settle_startup_failure<'a>(
        &'a self,
        session: &'a mut mongodb::ClientSession,
        fence: u64,
        command: &'a AdmissionReceipt,
        hold: Option<&'a str>,
        failure: &'a CommandFailure,
    ) -> Result<(), CommandApplyError> {
        // The inherent method of the command store, not this trait method.
        MongoSandboxStore::settle_startup_failure(self, session, fence, command, hold, failure)
            .await
    }
}

impl StartupSessions for MongoSandboxStore {
    fn session_cleanup(&self) -> &Arc<QuarantineCapacity> {
        &self.transaction_quarantine
    }

    fn on_client(&self, client: &mongodb::Client) -> Self {
        self.with_isolated_client(client)
    }

    async fn admitted_session<'a>(
        &'a self,
        member: &'a str,
        deadline: Instant,
        operation: &'static str,
    ) -> Result<(GuardedSession, Option<AdmittedTransaction>), SandboxStoreError> {
        self.open_admitted_session(Some(member), deadline, operation)
            .await
            .map_err(AdmittedOpenError::into_conflict)
    }

    async fn in_publication_scope<T>(&self, work: impl std::future::Future<Output = T>) -> T {
        crate::store::work_publication::scope_if_active(self, work).await
    }
}

impl MongoAgentStartupCustody {
    pub(crate) async fn reserve_startup_purge(
        &self,
        claim: &AgentStartupClaim,
        context: &OperationContext,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<ReservedPurge>, SandboxStoreError> {
        let rollback = StartupCustody {
            claim,
            context,
            scope_is_current,
        };
        rollback.reserve_purge(&*self.store, self.deadline()).await
    }

    pub(crate) async fn publish_open_notice(
        &self,
        claim: &AgentStartupClaim,
        context: &OperationContext,
        notice: OpenAgentSignInNotice,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let custody = StartupCustody {
            claim,
            context,
            scope_is_current,
        };
        custody
            .publish_notice(&*self.store, &notice, store_deadline())
            .await
    }

    pub(crate) async fn publish_failed_startup(
        &self,
        claim: &AgentStartupClaim,
        context: &OperationContext,
        proof: &StartupRollbackProof,
        cause: RollbackCause,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let failure = FailedStartup {
            rollback: StartupCustody {
                claim,
                context,
                scope_is_current,
            },
            proof,
            cause,
            appended_at: layer2_core::now_rfc3339(),
        };
        failure.publish(&*self.store, self.deadline()).await
    }

    pub(crate) async fn schedule_startup_hold(
        &self,
        claim: &AgentStartupClaim,
        context: &OperationContext,
        retry_not_before_ms: i64,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let custody = StartupCustody {
            claim,
            context,
            scope_is_current,
        };
        custody
            .schedule_hold(&*self.store, retry_not_before_ms, self.deadline())
            .await
    }

    #[cfg(test)]
    pub(crate) async fn reconcile_startup_hold(
        &self,
        claim: &AgentStartupClaim,
        expected: &Document,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<Confirmed<()>>, SandboxStoreError> {
        cma_core_store::agent_log_segments::startup_failure::settlement::reconcile_hold(
            &*self.store,
            claim,
            expected,
            scope_is_current,
            self.deadline(),
        )
        .await
    }
}

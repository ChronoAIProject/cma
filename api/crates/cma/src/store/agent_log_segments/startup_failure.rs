//! Publish a failed Agent startup from exact receiver evidence.
use std::sync::Arc;

use futures_util::future::BoxFuture;
use layer2_core::profiles::SkillRef;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{AgentStartupClaim, SandboxStoreError};
use layer2_core::sandbox::{
    Agent, AgentLogEntry, ResolvedAgentSkill, Sandbox, SandboxEvent, SandboxEventKind, Workspace,
};
use layer2_core::SandboxId;
use mongodb::bson::Document;
use mongodb::ClientSession;

use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext, RollbackCause};
#[cfg(test)]
use crate::store::agent_failure_pacing::ownership::SETTLED_OPERATION;
use crate::store::agent_log_integrity::{
    scan_complete_log_with_policy, IntegrityFailurePolicy, LogSummary, TransactionLogError,
};
use crate::store::agent_log_segments::admission::first_message::command_witness;
use crate::store::agent_log_segments::{
    source_keys::CmaReadPort, transaction_scope::TransactionScope,
};
use crate::store::agent_log_telemetry::ScanCaller;
use crate::store::agent_ownership::admission::{store_deadline, AdmittedOpenError};
use crate::store::agent_worker_transaction::prepared_open_ready::read_startup_hierarchy;
use crate::store::agent_worker_transaction::{
    fence_startup_receiver, pin_startup_hierarchy, startup_hierarchy,
};
use crate::store::sandbox_events::{append_in_transaction, TransactionEventError};
use crate::store::sandbox_usage::save::record_saved;
use crate::store::startup_open::StartupRollbackProof;
use crate::store::transaction_terminal::{AdmittedTransaction, GuardedSession};
use crate::store::trigger_first_messages::require_receipt;
use crate::store::work_publication::scope_if_active;
use crate::store::MongoSandboxStore;
use cma_core_store::agent_log_segments::startup_failure::application::{
    AgentProof, ClaimedRows, ParentHold, ReadParents, StartupEnd,
};
use cma_core_store::agent_log_segments::startup_failure::attempt::{ReadSessions, WriteSessions};
use cma_core_store::agent_log_segments::startup_failure::claim::{
    StartupCommandWitness, StartupCustody,
};
use cma_core_store::agent_log_segments::startup_failure::lineage::{self, LineageSteps};
use cma_core_store::agent_log_segments::startup_failure::notice::evidence;
use cma_core_store::agent_log_segments::startup_failure::notice::publication::{
    self, NoticeSteps, SignInRows,
};
use cma_core_store::agent_log_segments::startup_failure::parent;
use cma_core_store::agent_log_segments::startup_failure::reservation::{HoldSteps, ReservedPurge};
use cma_core_store::agent_log_segments::startup_failure::settlement::FailureSteps;
use cma_core_store::agent_log_segments::startup_failure::worktree_refusal::FailedStartup;
use cma_core_store::guarded::GuardedWriteError;
use cma_core_store::sandbox_transactions::ApplyError as CreateError;
use layer3_adapter::wire::v4::OpenAgentSignInNotice;
use tokio::time::Instant;

pub(crate) use cma_core_store::agent_log_segments::startup_failure::notice::evidence::startup_revision_filter;
#[cfg(test)]
pub(crate) use cma_core_store::agent_log_segments::startup_failure::parent::bootstrap_failure;
pub(in crate::store) use cma_core_store::agent_log_segments::startup_failure::purged_message::hydrate_purged_first_message;
#[cfg(test)]
mod projection;
#[cfg(test)]
pub(crate) mod tests;
#[cfg(test)]
use cma_core_store::agent_log_segments::startup_failure::projection::{binding, WITNESS};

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

type Answer<'a, T, E> = BoxFuture<'a, Result<T, E>>;

/// Read every row of a log without segments. Damage is reported and not quarantined.
fn complete_log<'a>(
    store: &'a MongoSandboxStore,
    agent: &'a Agent,
    session: &'a mut ClientSession,
) -> Answer<'a, (LogSummary, Vec<AgentLogEntry>), TransactionLogError> {
    Box::pin(async move {
        let mut entries = Vec::new();
        let summary = scan_complete_log_with_policy(
            ScanCaller::Other,
            store,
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
    })
}

/// Append one event of a Sandbox with the usage that follows from it.
pub(in crate::store) fn append_event<'a>(
    store: &'a MongoSandboxStore,
    session: &'a mut ClientSession,
    sandbox: &'a SandboxId,
    at: String,
    kind: SandboxEventKind,
) -> Answer<'a, SandboxEvent, TransactionEventError> {
    Box::pin(append_in_transaction(store, session, sandbox, at, kind))
}

/// Meter a Sandbox after its lifecycle write.
pub(in crate::store) fn meter_saved<'a>(
    store: &'a MongoSandboxStore,
    session: &'a mut ClientSession,
    sandbox: &'a Sandbox,
    expected_revision: u64,
) -> Answer<'a, (), TransactionEventError> {
    Box::pin(record_saved(store, session, sandbox, expected_revision))
}

/// Read the durable first command that the row of an Agent names.
fn read_command<'a>(
    store: &'a MongoSandboxStore,
    row: &'a Document,
    agent: &'a Agent,
    session: &'a mut ClientSession,
) -> Answer<'a, StartupCommandWitness, GuardedWriteError> {
    Box::pin(command_witness(store, row, agent, session))
}

/// The application's rule for the skills that a startup may use.
fn check_skills(selected: &[SkillRef], resolved: &[ResolvedAgentSkill]) -> Result<(), String> {
    crate::sandbox::validate_skill_selection(selected, resolved).map_err(|error| error.to_string())
}

/// Keep the parents of an Agent as this reader found them.
fn parent_hold(read: ReadParents<MongoSandboxStore>) -> ParentHold<MongoSandboxStore> {
    ParentHold {
        read,
        fence_receiver: |store, agent, member, epoch, session| {
            Box::pin(fence_startup_receiver(store, agent, member, epoch, session))
        },
        pin: |store, hierarchy, session| Box::pin(pin_startup_hierarchy(store, hierarchy, session)),
    }
}

/// Prove and hold the claimed rows of a startup.
fn claimed_rows() -> ClaimedRows<MongoSandboxStore> {
    ClaimedRows {
        agent: AgentProof {
            check_skills,
            read_binding: |store, agent, session| Box::pin(require_receipt(store, agent, session)),
        },
        parents: parent_hold(|store, agent, session| {
            Box::pin(startup_hierarchy(store, agent, session))
        }),
    }
}

/// End a starting Agent with its log, its event and its first command.
fn startup_end() -> StartupEnd<MongoSandboxStore> {
    StartupEnd {
        read_command,
        complete_log,
        append_event,
        fail_command: |store, session, fence, command, hold, failure| {
            Box::pin(store.settle_startup_failure(session, fence, command, hold, failure))
        },
    }
}

/// Open a session with the write permit of this member.
fn open_session<'a>(
    store: &'a MongoSandboxStore,
    member: &'a str,
    deadline: Instant,
    operation: &'static str,
) -> Answer<'a, (GuardedSession, Option<AdmittedTransaction>), SandboxStoreError> {
    Box::pin(async move {
        store
            .open_admitted_session(Some(member), deadline, operation)
            .await
            .map_err(AdmittedOpenError::into_conflict)
    })
}

/// Run the work under the publication scope that is active, if there is one.
fn in_publication_scope<'a, T: Send + 'static>(
    store: &'a MongoSandboxStore,
    work: BoxFuture<'a, T>,
) -> BoxFuture<'a, T> {
    Box::pin(scope_if_active(store, work))
}

/// The sessions that read a write of a startup back.
fn read_sessions<R: Send + 'static>() -> ReadSessions<MongoSandboxStore, CmaReadPort, R> {
    ReadSessions {
        cleanup: |store| &store.transaction_quarantine,
        on_client: MongoSandboxStore::with_isolated_client,
        logs: MongoSandboxStore::logs,
        publication_scope: in_publication_scope,
    }
}

/// The sessions of a write of a startup and of its read-back.
fn write_sessions<W: Send + 'static, R: Send + 'static>(
) -> WriteSessions<MongoSandboxStore, CmaReadPort, W, R> {
    WriteSessions {
        open_session,
        publication_scope: in_publication_scope,
        read_back: read_sessions(),
    }
}

/// End the Agent that a lifecycle Create reserved, on the transaction that fails its Sandbox.
pub(in crate::store) async fn fail_bootstrap(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    parent: &Sandbox,
    workspace: Option<&Workspace>,
    operation_id: &str,
    at: &str,
) -> Result<(), CreateError> {
    let end = startup_end();
    parent::fail_bootstrap(
        store.logs(),
        &end,
        scope,
        parent,
        workspace,
        operation_id,
        at,
    )
    .await
}

/// Refuse a claimed startup whose parents changed. True means that the refusal is stored.
pub(in crate::store) async fn reject_lineage(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    scope_is_current: &(dyn Fn() -> bool + Sync),
    at: &str,
    deadline: Instant,
) -> Result<bool, SandboxStoreError> {
    let steps = LineageSteps {
        open_session,
        check_skills,
        parents: parent_hold(|store, agent, session| {
            Box::pin(read_startup_hierarchy(store, agent, session))
        }),
        end: startup_end(),
    };
    lineage::reject_lineage(store.logs(), &steps, claim, scope_is_current, at, deadline).await
}

/// Record that an Agent became ready without another sign-in request.
pub(in crate::store) async fn record_sign_in_complete(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    sandbox: &Sandbox,
    current: &Agent,
    next: &Agent,
    lease: &ActiveOpLease,
) -> Result<(), GuardedWriteError> {
    let rows = SignInRows {
        store: store.logs(),
        schema: crate::store::sandboxes::SCHEMA,
        record_saved: meter_saved,
    };
    publication::record_sign_in_complete(&rows, scope, sandbox, current, next, lease).await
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
        let (sessions, claimed) = (write_sessions(), claimed_rows());
        rollback
            .reserve_purge(&*self.store, &sessions, &claimed, self.deadline())
            .await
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
        let steps = NoticeSteps {
            open_session,
            claimed: claimed_rows(),
            read_command,
            complete_log,
            sandbox_rows: crate::store::sandboxes::SCHEMA,
            record_saved: meter_saved,
        };
        custody
            .publish_notice(self.store.logs(), &steps, &notice, store_deadline())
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
        let steps = FailureSteps {
            claimed: claimed_rows(),
            end: startup_end(),
            command_failed: |store, session, startup, fence, command, hold, failure| {
                Box::pin(
                    store.startup_failure_matches(session, startup, fence, command, hold, failure),
                )
            },
        };
        failure
            .publish(&*self.store, &write_sessions(), &steps, self.deadline())
            .await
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
        let steps = HoldSteps {
            claimed: claimed_rows(),
            complete_log,
        };
        let (sessions, until) = (write_sessions(), retry_not_before_ms);
        custody
            .schedule_hold(&*self.store, &sessions, &steps, until, self.deadline())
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
            &read_sessions(),
            claim,
            expected,
            scope_is_current,
            self.deadline(),
        )
        .await
    }
}

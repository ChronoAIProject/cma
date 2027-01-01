//! Lend the domain work of the application to the shared conversation publication.
//! Nothing that is lent here starts, restarts, commits or aborts a transaction.
use super::{source_keys::CmaReadPort, transaction_scope::TransactionScope};
#[cfg(test)]
use crate::store::agent_log_telemetry::ScanCaller;
use crate::store::{
    agent_commands,
    agent_conversation_store::{self as domain, ApplyError, ConversationReceipt},
    agent_log_integrity::TransactionLogError,
    agent_ownership::FenceError,
    cancel_output_revisions,
    sandbox_mongo::MongoSandboxStore,
};
use cma_core_store::agent_log_segments::conversation::{
    self as shared, ConversationWork, WriterOwnership,
};
use cma_core_store::checkpoint_replay_authority::readback;
use futures_util::future::BoxFuture;
use layer2_core::{
    agent_ownership::OwnershipToken,
    sandbox::{
        store::{
            AgentConversationCapacitySettlement, AgentConversationMutation, AgentMessageCheckpoint,
            SandboxStoreError,
        },
        Agent, AgentLogKind,
    },
    AgentId,
};
use mongodb::{bson::Document, ClientSession};

pub(in crate::store) use cma_core_store::agent_log_segments::conversation::{
    retirement::{plan_retirement, RetirementPublication},
    PublicationSource,
};

type Applied<T> = Result<T, TransactionLogError>;

/// Keep each class of a lent refusal.
pub(in crate::store) fn applied(error: impl Into<ApplyError>) -> TransactionLogError {
    match error.into() {
        ApplyError::Domain(error) => TransactionLogError::Domain(error),
        ApplyError::Driver(error) => TransactionLogError::Driver(error),
    }
}

// formal: no decision — Bind the ownership of this member to the fence of a checkpoint writer.
fn writer_ownership(store: &MongoSandboxStore) -> WriterOwnership<MongoSandboxStore> {
    WriterOwnership {
        owned: store.agent_ownership.is_some(),
        fence: fence_owner,
    }
}

// formal: no decision — Bind the domain work of the application to one publication.
fn conversation_work(
    store: &MongoSandboxStore,
) -> ConversationWork<'_, MongoSandboxStore, CmaReadPort> {
    ConversationWork {
        store: store.logs(),
        retain_turn_timeout: |store, session| {
            Box::pin(crate::store::turn_timeouts::floor::retain(store, session))
        },
        sequence_interrupt: cancel_output_revisions::sequence_interrupt,
        fence_running_work: |store, id, session| {
            Box::pin(async move {
                store
                    .fence_agent_effect_transaction(id, session)
                    .await
                    .map_err(applied)
            })
        },
        record_passed_output,
        enqueue_suggestions: |store, agent, logs, session| {
            Box::pin(crate::store::suggestions::enqueue(
                store, agent, logs, session,
            ))
        },
    }
}

// formal: no decision — Record the confirmed choice and the passed output of one replacement, in this order.
fn record_passed_output(
    row: &Document,
    current: &Agent,
    next: &Agent,
    entries: &[AgentLogKind],
    fields: &mut Document,
) {
    crate::store::retained_choice_warning::record_confirmation(entries, row, next, fields);
    cancel_output_revisions::record(row, current, next, entries, fields);
}

/// Fence the ownership that this member holds.
fn fence_owner<'a>(
    store: &'a MongoSandboxStore,
    owner: &'a OwnershipToken,
    session: &'a mut ClientSession,
) -> BoxFuture<'a, Applied<()>> {
    Box::pin(async move {
        let Some(ownership) = &store.agent_ownership else {
            return Ok(());
        };
        ownership
            .fence_transaction_typed(owner, session)
            .await
            .map_err(applied)
    })
}

/// Publish on a log without segments, as the ordinary writer does for a row that was read already.
#[cfg(test)]
pub(in crate::store) async fn publish_unsegmented(
    caller: ScanCaller,
    store: &MongoSandboxStore,
    observed: (Agent, Document),
    mutation: &AgentConversationMutation,
    session: &mut ClientSession,
) -> Result<ConversationReceipt, ApplyError> {
    use cma_core_store::conversation_publication::{publish_unsegmented, UnsegmentedPublication};
    let publication = UnsegmentedPublication {
        caller,
        observed,
        mutation,
        capacity: None,
        checkpoint: None,
        installs: shared::rules::InstalledCheckpoint::Carried,
        installed: None,
    };
    Ok(publish_unsegmented(&conversation_work(store), publication, session).await?)
}

/// Keep the driver error and name the command refusal as before.
pub(in crate::store) fn settled(error: agent_commands::ApplyError) -> TransactionLogError {
    match error {
        agent_commands::ApplyError::Driver(error) => TransactionLogError::Driver(error),
        agent_commands::ApplyError::Domain(error) => {
            TransactionLogError::Domain(agent_commands::binding::domain_error(error))
        }
    }
}

pub(in crate::store) async fn fence_checkpoint_writer(
    store: &MongoSandboxStore,
    id: &AgentId,
    owner: Option<&OwnershipToken>,
    scope: &mut TransactionScope<'_>,
) -> Result<(), FenceError> {
    shared::fence_checkpoint_writer(store.logs(), &writer_ownership(store), id, owner, scope)
        .await
        .map_err(|error| match error {
            TransactionLogError::Domain(error) => FenceError::Domain(error),
            TransactionLogError::Driver(error) => FenceError::Driver(error),
        })
}

/// Prove that the writer of a stored checkpoint may still answer. Nothing of it is committed.
pub(in crate::store) async fn require_checkpoint_writer(
    store: &MongoSandboxStore,
    writer: (&AgentId, Option<&OwnershipToken>),
    authority: Option<shared::ReplayAuthority<'_>>,
    next: &AgentMessageCheckpoint,
    session: &mut ClientSession,
) -> Result<(), TransactionLogError> {
    let ownership = writer_ownership(store);
    readback::require_checkpoint_writer(store.logs(), &ownership, writer, authority, next, session)
        .await
}

#[cfg(test)]
pub(in crate::store) async fn read_and_fence_checkpoint(
    store: &MongoSandboxStore,
    id: &AgentId,
    authority: Option<shared::ReplayAuthority<'_>>,
    next: &AgentMessageCheckpoint,
    scope: &mut TransactionScope<'_>,
) -> Result<(Document, Agent, Option<AgentMessageCheckpoint>), ApplyError> {
    Ok(shared::read_and_fence_checkpoint(store.logs(), id, authority, next, scope).await?)
}

pub(in crate::store) async fn apply(
    source: PublicationSource<'_>,
    store: &MongoSandboxStore,
    mutation: &AgentConversationMutation,
    capacity: Option<&AgentConversationCapacitySettlement>,
    checkpoint: Option<&AgentMessageCheckpoint>,
    adoption: Option<&adoption::Prepared>,
    scope: &mut TransactionScope<'_>,
) -> Result<ConversationReceipt, ApplyError> {
    let work = conversation_work(store);
    Ok(shared::apply(
        source, &work, mutation, capacity, checkpoint, adoption, scope,
    )
    .await?)
}

pub(in crate::store) mod adoption {
    //! Bind the optional adoption, and keep the large proof futures off the caller's stack.
    use super::*;
    use cma_core_store::agent_log_segments::conversation::adoption as shared;

    pub(in crate::store) use shared::Prepared;

    impl MongoSandboxStore {
        /// A process-local dispatch switch, never authority to admit a publication.
        pub(crate) fn with_segment_adoption_enabled(mut self, enabled: bool) -> Self {
            self.segment_adoption_enabled = enabled;
            self
        }
    }

    // formal: no decision — Bind the domain work of the application to the preflight of an adoption.
    fn preflight_work() -> shared::PreflightWork<MongoSandboxStore> {
        shared::PreflightWork {
            sequence_interrupt: cancel_output_revisions::sequence_interrupt,
            require_owner: |store, agent, session| {
                Box::pin(async move {
                    store
                        .require_agent_owner_in_session(agent, session)
                        .await
                        .map_err(applied)
                })
            },
        }
    }

    // formal: no decision — Prepare an adoption under the switch of this process.
    pub(in crate::store) async fn prepare(
        store: &MongoSandboxStore,
        mutation: &AgentConversationMutation,
        checkpoint: Option<&AgentMessageCheckpoint>,
    ) -> Result<Option<Prepared>, SandboxStoreError> {
        let (adopts, work) = (store.segment_adoption_enabled, preflight_work());
        shared::prepare(store.logs(), mutation, checkpoint, adopts, &work).await
    }

    #[cfg(test)]
    pub(in crate::store) async fn selected(
        store: &MongoSandboxStore,
        mutation: &AgentConversationMutation,
        checkpoint: Option<&AgentMessageCheckpoint>,
        scope: &mut TransactionScope<'_>,
    ) -> Result<
        Option<(
            Agent,
            cma_core_store::agent_log_segments::publication::PublicationIdentity,
        )>,
        ApplyError,
    > {
        Ok(shared::selected(store.logs(), mutation, checkpoint, &preflight_work(), scope).await?)
    }

    pub(in crate::store) fn prepare_boxed<'a>(
        store: &'a MongoSandboxStore,
        mutation: &'a AgentConversationMutation,
        checkpoint: Option<&'a AgentMessageCheckpoint>,
    ) -> BoxFuture<'a, Result<Option<Prepared>, SandboxStoreError>> {
        Box::pin(prepare(store, mutation, checkpoint))
    }

    pub(in crate::store) fn apply_boxed<'a, 'session>(
        source: PublicationSource<'a>,
        store: &'a MongoSandboxStore,
        mutation: &'a AgentConversationMutation,
        capacity: Option<&'a AgentConversationCapacitySettlement>,
        checkpoint: Option<&'a AgentMessageCheckpoint>,
        adoption: Option<&'a Prepared>,
        scope: &'a mut TransactionScope<'session>,
    ) -> BoxFuture<'a, Result<ConversationReceipt, ApplyError>> {
        Box::pin(super::apply(
            source, store, mutation, capacity, checkpoint, adoption, scope,
        ))
    }
}

pub(in crate::store) mod checkpoint {
    //! Bind the shared checkpoint to the error of the conversation store.
    use super::*;
    use cma_core_store::agent_log_segments::conversation::checkpoint as shared;
    use layer2_core::sandbox::{
        agent_io::{AdmittedAgentCommand, CommandLane},
        store::StaleTurnSettlement,
        turn_timeout::TurnTimeoutSettlement,
        AgentUpdateOutcome,
    };
    use shared::{Authority, CheckpointWork, TurnCommandWork};

    // formal: no decision — Bind the domain work of the application to one stored checkpoint.
    fn checkpoint_work(
        store: &MongoSandboxStore,
    ) -> CheckpointWork<'_, MongoSandboxStore, CmaReadPort> {
        CheckpointWork {
            publication: conversation_work(store),
            fence_reopened: |store, agent, guard, session| {
                Box::pin(async move {
                    domain::reopen::validate_and_fence(store, agent, guard, session)
                        .await
                        .map_err(applied)
                })
            },
            settle_closed_turn,
        }
    }

    /// Settle the interrupt of a closed turn, then the response that completed it.
    fn settle_closed_turn<'a>(
        store: &'a MongoSandboxStore,
        previous: &'a Agent,
        completed: Option<u64>,
        receipt: &'a ConversationReceipt,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>> {
        use agent_commands::{reconcile, targeted_control};
        Box::pin(async move {
            targeted_control::settle_published_interrupt(store, previous, receipt, session)
                .await
                .map_err(settled)?;
            if let Some(turn) = completed {
                reconcile::settle_published_response(store, previous, turn, receipt, session)
                    .await
                    .map_err(settled)?;
            }
            Ok(())
        })
    }

    // formal: no decision — Write a settled command with its lane, and name every refusal a conflict.
    fn write_settled_command<'a>(
        store: &'a MongoSandboxStore,
        command: &'a AdmittedAgentCommand,
        expected_revision: u64,
        lane: &'a CommandLane,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>> {
        Box::pin(async move {
            agent_commands::worker_apply::write(store, command, expected_revision, lane, session)
                .await
                .map_err(|error| match error {
                    agent_commands::ApplyError::Driver(error) => TransactionLogError::Driver(error),
                    _ => SandboxStoreError::Conflict.into(),
                })
        })
    }

    pub(in crate::store) async fn apply_turn_policy(
        store: &MongoSandboxStore,
        proof: &TurnTimeoutSettlement,
        scope: &mut TransactionScope<'_>,
    ) -> Result<AdmittedAgentCommand, ApplyError> {
        let command = TurnCommandWork {
            orders: &store.agent_command_orders,
            write: write_settled_command,
        };
        Ok(shared::apply_turn_policy(&checkpoint_work(store), command, proof, scope).await?)
    }

    // formal: no decision — Bind the domain work of the application to the end of a stale turn.
    pub(in crate::store) async fn apply_stale_turn(
        store: &MongoSandboxStore,
        proof: &StaleTurnSettlement,
        scope: &mut TransactionScope<'_>,
    ) -> Applied<()> {
        shared::apply_stale_turn(&checkpoint_work(store), proof, scope).await
    }

    pub(in crate::store) async fn apply(
        store: &MongoSandboxStore,
        source: (&Agent, Option<&adoption::Prepared>),
        previous: Option<&AgentMessageCheckpoint>,
        next: &AgentMessageCheckpoint,
        mutation: Option<&AgentConversationMutation>,
        authority: &Authority,
        scope: &mut TransactionScope<'_>,
    ) -> Result<(AgentUpdateOutcome, Option<ConversationReceipt>), ApplyError> {
        let work = checkpoint_work(store);
        Ok(shared::apply(&work, source, previous, next, mutation, authority, scope).await?)
    }
}

#[cfg(test)]
use cma_core_store::agent_log_segments::{
    conversation::{identity, prepare_mutation, result_digest},
    writer_plan::AppendCapacity,
};

#[cfg(test)]
#[path = "conversation_tests.rs"]
mod tests;

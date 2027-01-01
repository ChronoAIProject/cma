//! Lend the domain work of the application to the shared conversation publication.
//! Nothing that is lent here starts, restarts, commits or aborts a transaction.
use super::{source_keys::CmaReadPort, transaction_scope::TransactionScope};
use crate::store::{
    agent_commands,
    agent_conversation_store::{self as domain, ApplyError, ConversationReceipt},
    agent_log_integrity::TransactionLogError,
    agent_log_telemetry::ScanCaller,
    agent_ownership::FenceError,
    sandbox_mongo::MongoSandboxStore,
};
use cma_core_store::agent_log_segments::conversation::rules::{
    passed_output_order, writer_fence_port, PassedOutputEffect,
};
use cma_core_store::agent_log_segments::conversation::{
    self as shared, ConversationWork, ReplayFence, SegmentWork, UnsegmentedPublication,
    WriterOwnership,
};
use cma_core_store::cancel_output_revisions;
use futures_util::future::BoxFuture;
use layer2_core::{
    agent_ownership::OwnershipToken,
    sandbox::{
        agent_io::CommandDispatch,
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

// formal: no decision — Bind the checkpoint rows of the application to the fence of a replay.
fn replay_fence() -> ReplayFence<MongoSandboxStore> {
    ReplayFence {
        require: domain::publication::require_checkpoint_replay,
        update: |store, current, row, update, session| {
            Box::pin(async move {
                domain::checkpoint::write_metadata(store, current, row, update, session)
                    .await
                    .map_err(applied)
            })
        },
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
        publish_unsegmented,
        notice_publication: store.notice_publication.as_deref(),
        segments: SegmentWork {
            fence_and_validate: |store, current, mutation, session| {
                Box::pin(async move {
                    domain::publication::before(store, current, mutation, session)
                        .await
                        .map_err(applied)
                })
            },
            validate_mutation: domain::validate_mutation,
            bind_domain,
            record_passed_output,
            checkpoint_lease_record: domain::publication::checkpoint_lease_record,
            enqueue_suggestions: |store, agent, logs, session| {
                Box::pin(crate::store::suggestions::enqueue(
                    store, agent, logs, session,
                ))
            },
        },
    }
}

// formal: blocked — Confirm the retained choice before recording cancellation of passed output revisions. | BSON document and Layer 2 log entries | Core Store decision: agent_log_segments::conversation::rules::passed_output_order. Both effects receive the original log batch and next Agent and update the same output document. | store::sandbox_mongo_integration_tests::command_ledger_tests::targeted_control_tests::public::cancel_output::paired_interrupt_crosses_usage_only_from_the_post_withdrawal_revision
fn record_passed_output(
    row: &Document,
    current: &Agent,
    next: &Agent,
    entries: &[AgentLogKind],
    fields: &mut Document,
) {
    for effect in passed_output_order() {
        match effect {
            PassedOutputEffect::ConfirmChoice => {
                crate::store::retained_choice_warning::record_confirmation(
                    entries, row, next, fields,
                );
            }
            PassedOutputEffect::CancelRevisions => {
                cancel_output_revisions::record(row, current, next, entries, fields);
            }
        }
    }
}

/// Fence the ownership that this member holds.
// formal: blocked — Invoke the installed owner service with the supplied token and session. | MongoDB and application owner service | Core Store decision: agent_log_segments::conversation::rules::writer_fence_port. Core Store rejects a missing or foreign token before this callback. An absent service writes nothing. | store::agent_conversation_store::checkpoint_tests::typed_fence::checkpoint_publication_and_replay_each_fence_the_owner_once
fn fence_owner<'a>(
    store: &'a MongoSandboxStore,
    owner: &'a OwnershipToken,
    session: &'a mut ClientSession,
) -> BoxFuture<'a, Applied<()>> {
    Box::pin(async move {
        let Some((ownership, owner)) = writer_fence_port(store.agent_ownership.as_ref(), owner)
        else {
            return Ok(());
        };
        ownership
            .fence_transaction_typed(owner, session)
            .await
            .map_err(applied)
    })
}

// formal: no decision — Bind the command, the settings and the queue of a mutation.
fn bind_domain<'a>(
    store: &'a MongoSandboxStore,
    current: &'a Agent,
    latest_turn: Option<u64>,
    mutation: &'a AgentConversationMutation,
    capacity: bool,
    session: &'a mut ClientSession,
) -> BoxFuture<'a, Applied<Option<CommandDispatch>>> {
    Box::pin(async move {
        domain::publication::bind_domain(store, current, latest_turn, mutation, capacity, session)
            .await
            .map_err(applied)
    })
}

/// Publish on a log without segments, for the named reader of the log.
fn publish_unsegmented<'a>(
    store: &'a MongoSandboxStore,
    publication: UnsegmentedPublication<'a>,
    session: &'a mut ClientSession,
) -> BoxFuture<'a, Applied<ConversationReceipt>> {
    let caller = if publication.conversation {
        ScanCaller::ConversationPublication
    } else {
        ScanCaller::Checkpoint
    };
    Box::pin(async move {
        domain::publication::apply_mutation_with_capacity(
            caller,
            store,
            publication.observed,
            publication.mutation,
            session,
            publication.capacity,
            publication.checkpoint,
            publication.finishes_text,
        )
        .await
        .map_err(applied)
    })
}

/// Keep the driver error and name the command refusal as before.
fn settled(error: agent_commands::ApplyError) -> TransactionLogError {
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

#[cfg(test)]
pub(in crate::store) async fn read_and_fence_checkpoint(
    store: &MongoSandboxStore,
    id: &AgentId,
    authority: Option<shared::ReplayAuthority<'_>>,
    next: &AgentMessageCheckpoint,
    scope: &mut TransactionScope<'_>,
) -> Result<(Document, Agent, Option<AgentMessageCheckpoint>), ApplyError> {
    Ok(
        shared::read_and_fence_checkpoint(
            store.logs(),
            &replay_fence(),
            id,
            authority,
            next,
            scope,
        )
        .await?,
    )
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
    use crate::store::agent_log_integrity::{self as integrity, LogSummary};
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
            validate_mutation: domain::validate_mutation,
            require_owner: |store, agent, session| {
                Box::pin(async move {
                    store
                        .require_agent_owner_in_session(agent, session)
                        .await
                        .map_err(applied)
                })
            },
            validate_preconditions: |store, current, mutation, session| {
                Box::pin(async move {
                    domain::publication::validate_preconditions(store, current, mutation, session)
                        .await
                        .map_err(applied)
                })
            },
            bind_domain,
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

    pub(in crate::store) fn publication_summary_boxed<'a>(
        at_head: bool,
        store: &'a MongoSandboxStore,
        current: &'a Agent,
        row: &'a Document,
        caller: ScanCaller,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<LogSummary>> {
        if at_head {
            Box::pin(shared::settled_summary(store.logs(), current, row, session))
        } else {
            Box::pin(integrity::publication_summary(
                caller, store, current, row, session,
            ))
        }
    }

    pub(in crate::store) fn bind_domain_boxed<'a>(
        store: &'a MongoSandboxStore,
        current: &'a Agent,
        latest_turn: Option<u64>,
        mutation: &'a AgentConversationMutation,
        capacity: bool,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<Option<CommandDispatch>, ApplyError>> {
        Box::pin(domain::publication::bind_domain(
            store,
            current,
            latest_turn,
            mutation,
            capacity,
            session,
        ))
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
    use cma_core_store::{
        agent_log_segments::conversation::checkpoint as shared,
        conversation_capacity_prefix::PrefixPersistenceError,
    };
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
            fence: replay_fence(),
            replay: domain::checkpoint::replay,
            replay_at_anchor: |stored, next| {
                domain::checkpoint::replay_at_anchor(stored, next, true)
            },
            write: write_checkpoint,
            fence_reopened: |store, agent, guard, session| {
                Box::pin(async move {
                    domain::reopen::validate_and_fence(store, agent, guard, session)
                        .await
                        .map_err(applied)
                })
            },
            preserve_capacity_prefix: |store, row, proof, session| {
                Box::pin(async move {
                    store
                        .core()
                        .preserve_conversation_capacity_prefix(row, proof, session)
                        .await
                        .map_err(|error| match error {
                            PrefixPersistenceError::Domain(error) => error.into(),
                            PrefixPersistenceError::Driver(error) => {
                                TransactionLogError::Driver(error)
                            }
                        })
                })
            },
            settle_closed_turn,
        }
    }

    /// Write the checkpoint against the row that was read, or against the present one.
    fn write_checkpoint<'a>(
        store: &'a MongoSandboxStore,
        current: &'a Agent,
        row: Option<&'a Document>,
        checkpoint: &'a AgentMessageCheckpoint,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>> {
        let checkpoint = Some(checkpoint);
        Box::pin(async move {
            match row {
                Some(row) => {
                    domain::checkpoint::write_from_row(store, current, row, checkpoint, session)
                        .await
                }
                None => domain::checkpoint::write(store, current, checkpoint, session).await,
            }
            .map_err(applied)
        })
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

//! Lend the domain work of the application to the shared conversation publication.
//! Nothing that is lent here starts, restarts, commits or aborts a transaction.
use super::transaction_scope::TransactionScope;
use crate::store::{
    agent_commands,
    agent_conversation_store::{self as domain, ApplyError, ConversationReceipt},
    agent_log_integrity::TransactionLogError,
    agent_log_telemetry::ScanCaller,
    agent_ownership::FenceError,
    sandbox_mongo::MongoSandboxStore,
};
use cma_core_store::agent_log_segments::conversation::{
    self as shared, ConversationStore, ReplayAuthority, UnsegmentedPublication,
};
use futures_util::future::BoxFuture;
use layer2_core::{
    agent_ownership::OwnershipToken,
    sandbox::{
        agent_io::{AdmittedAgentCommand, CommandDispatch, CommandLane},
        store::{
            AgentConversationCapacitySettlement, AgentConversationMutation, AgentMessageCheckpoint,
            AgentReopenGuard, SandboxStoreError,
        },
        Agent, AgentLogEntry, AgentLogKind, AgentUpdateOutcome,
    },
    AgentId,
};
use mongodb::{bson::Document, ClientSession, Collection};

pub(in crate::store) use cma_core_store::agent_log_segments::conversation::{
    retirement::{plan_retirement, RetirementPublication},
    PublicationSource,
};

type Applied<T> = Result<T, TransactionLogError>;

// formal: no decision — Keep each class of a lent refusal.
fn applied(error: ApplyError) -> TransactionLogError {
    match error {
        ApplyError::Domain(error) => TransactionLogError::Domain(error),
        ApplyError::Driver(error) => TransactionLogError::Driver(error),
    }
}

// formal: no decision — Keep each class of a refused fence.
fn fenced(error: FenceError) -> TransactionLogError {
    match error {
        FenceError::Domain(error) => TransactionLogError::Domain(error),
        FenceError::Driver(error) => TransactionLogError::Driver(error),
    }
}

impl ConversationStore for MongoSandboxStore {
    fn adopts_segments(&self) -> bool {
        self.segment_adoption_enabled
    }

    fn owns_agents(&self) -> bool {
        self.agent_ownership.is_some()
    }

    fn command_orders(&self) -> &Collection<Document> {
        &self.agent_command_orders
    }

    fn fence_owner<'a>(
        &'a self,
        owner: &'a OwnershipToken,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>> {
        Box::pin(async move {
            let Some(ownership) = &self.agent_ownership else {
                return Ok(());
            };
            ownership
                .fence_transaction_typed(owner, session)
                .await
                .map_err(fenced)
        })
    }

    fn require_owner<'a>(
        &'a self,
        agent: &'a AgentId,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>> {
        Box::pin(async move {
            self.require_agent_owner_in_session(agent, session)
                .await
                .map_err(fenced)
        })
    }

    fn retain_turn_timeout<'a>(
        &'a self,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, mongodb::error::Result<()>> {
        Box::pin(crate::store::turn_timeouts::floor::retain(self, session))
    }

    fn sequence_interrupt(
        row: &Document,
        current: &Agent,
        mutation: &AgentConversationMutation,
    ) -> Option<Box<AgentConversationMutation>> {
        crate::store::cancel_output_revisions::sequence_interrupt(row, current, mutation)
    }

    fn record_passed_output(
        row: &Document,
        before: &Agent,
        after: &Agent,
        logs: &[AgentLogKind],
        fields: &mut Document,
    ) {
        crate::store::cancel_output_revisions::record(row, before, after, logs, fields);
    }

    fn validate_mutation(
        current: &Agent,
        last: u64,
        mutation: &AgentConversationMutation,
    ) -> Result<(), SandboxStoreError> {
        domain::validate_mutation(current, last, mutation)
    }

    fn validate_preconditions<'a>(
        &'a self,
        current: &'a Agent,
        mutation: &'a AgentConversationMutation,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>> {
        Box::pin(async move {
            domain::publication::validate_preconditions(self, current, mutation, session)
                .await
                .map_err(applied)
        })
    }

    fn fence_and_validate<'a>(
        &'a self,
        current: &'a Agent,
        mutation: &'a AgentConversationMutation,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>> {
        Box::pin(async move {
            domain::publication::before(self, current, mutation, session)
                .await
                .map_err(applied)
        })
    }

    fn bind_domain<'a>(
        &'a self,
        current: &'a Agent,
        latest_turn: Option<u64>,
        mutation: &'a AgentConversationMutation,
        capacity: bool,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<Option<CommandDispatch>>> {
        Box::pin(async move {
            domain::publication::bind_domain(
                self,
                current,
                latest_turn,
                mutation,
                capacity,
                session,
            )
            .await
            .map_err(applied)
        })
    }

    fn publish_unsegmented<'a>(
        &'a self,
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
                self,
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

    fn enqueue_suggestions<'a>(
        &'a self,
        agent: &'a Agent,
        logs: &'a [AgentLogEntry],
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>> {
        Box::pin(crate::store::suggestions::enqueue(
            self, agent, logs, session,
        ))
    }

    fn checkpoint_lease_record(row: &Document, update: &str) -> Document {
        domain::publication::checkpoint_lease_record(row, update)
    }

    fn require_checkpoint_replay(
        authority: ReplayAuthority<'_>,
        actual: &Agent,
        row: &Document,
        saved: &AgentMessageCheckpoint,
        next: &AgentMessageCheckpoint,
    ) -> Result<(), SandboxStoreError> {
        domain::publication::require_checkpoint_replay(authority, actual, row, saved, next)
    }

    fn replay(
        stored: Option<&AgentMessageCheckpoint>,
        next: &AgentMessageCheckpoint,
    ) -> Result<Option<AgentUpdateOutcome>, SandboxStoreError> {
        domain::checkpoint::replay(stored, next)
    }

    fn replay_at_anchor(
        stored: Option<&AgentMessageCheckpoint>,
        next: &AgentMessageCheckpoint,
    ) -> Result<Option<AgentUpdateOutcome>, SandboxStoreError> {
        domain::checkpoint::replay_at_anchor(stored, next, true)
    }

    fn update_checkpoint_metadata<'a>(
        &'a self,
        current: &'a Agent,
        row: &'a Document,
        update: Document,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>> {
        Box::pin(async move {
            domain::checkpoint::write_metadata(self, current, row, update, session)
                .await
                .map_err(applied)
        })
    }

    fn write_checkpoint<'a>(
        &'a self,
        current: &'a Agent,
        row: Option<&'a Document>,
        checkpoint: &'a AgentMessageCheckpoint,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>> {
        let checkpoint = Some(checkpoint);
        Box::pin(async move {
            match row {
                Some(row) => {
                    domain::checkpoint::write_from_row(self, current, row, checkpoint, session)
                        .await
                }
                None => domain::checkpoint::write(self, current, checkpoint, session).await,
            }
            .map_err(applied)
        })
    }

    fn fence_reopened<'a>(
        &'a self,
        agent: &'a Agent,
        guard: &'a AgentReopenGuard,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>> {
        Box::pin(async move {
            domain::reopen::validate_and_fence(self, agent, guard, session)
                .await
                .map_err(applied)
        })
    }

    fn preserve_capacity_prefix<'a>(
        &'a self,
        row: &'a Document,
        proof: &'a AgentConversationCapacitySettlement,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>> {
        Box::pin(async move {
            domain::capacity_prefix::preserve(self, row, proof, session)
                .await
                .map_err(applied)
        })
    }

    fn settle_closed_turn<'a>(
        &'a self,
        previous: &'a Agent,
        completed: Option<u64>,
        receipt: &'a ConversationReceipt,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>> {
        use agent_commands::{reconcile, targeted_control};
        Box::pin(async move {
            targeted_control::settle_published_interrupt(self, previous, receipt, session)
                .await
                .map_err(settled)?;
            if let Some(turn) = completed {
                reconcile::settle_published_response(self, previous, turn, receipt, session)
                    .await
                    .map_err(settled)?;
            }
            Ok(())
        })
    }

    fn write_settled_command<'a>(
        &'a self,
        command: &'a AdmittedAgentCommand,
        expected_revision: u64,
        lane: &'a CommandLane,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>> {
        Box::pin(async move {
            agent_commands::worker_apply::write(self, command, expected_revision, lane, session)
                .await
                .map_err(|error| match error {
                    agent_commands::ApplyError::Driver(error) => TransactionLogError::Driver(error),
                    _ => SandboxStoreError::Conflict.into(),
                })
        })
    }
}

// formal: no decision — Keep the driver error and name the command refusal as before.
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
    shared::fence_checkpoint_writer(store, id, owner, scope)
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
    authority: Option<ReplayAuthority<'_>>,
    next: &AgentMessageCheckpoint,
    scope: &mut TransactionScope<'_>,
) -> Result<(Document, Agent, Option<AgentMessageCheckpoint>), ApplyError> {
    Ok(shared::read_and_fence_checkpoint(store, id, authority, next, scope).await?)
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
    Ok(shared::apply(
        source, store, mutation, capacity, checkpoint, adoption, scope,
    )
    .await?)
}

pub(in crate::store) mod adoption {
    //! Bind the optional adoption, and keep the large proof futures off the caller's stack.
    use super::*;
    use crate::store::agent_log_integrity::{self as integrity, LogSummary};
    use cma_core_store::agent_log_segments::conversation::adoption as shared;

    pub(in crate::store) use shared::{prepare, Prepared};

    impl MongoSandboxStore {
        /// A process-local dispatch switch, never authority to admit a publication.
        pub(crate) fn with_segment_adoption_enabled(mut self, enabled: bool) -> Self {
            self.segment_adoption_enabled = enabled;
            self
        }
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
            Box::pin(shared::settled_summary(store, current, row, session))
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
    use cma_core_store::agent_log_segments::conversation::checkpoint as shared;
    use layer2_core::sandbox::{store::StaleTurnSettlement, turn_timeout::TurnTimeoutSettlement};
    use shared::Authority;

    pub(in crate::store) async fn apply_turn_policy(
        store: &MongoSandboxStore,
        proof: &TurnTimeoutSettlement,
        scope: &mut TransactionScope<'_>,
    ) -> Result<AdmittedAgentCommand, ApplyError> {
        Ok(shared::apply_turn_policy(store, proof, scope).await?)
    }

    pub(in crate::store) async fn apply_stale_turn(
        store: &MongoSandboxStore,
        proof: &StaleTurnSettlement,
        scope: &mut TransactionScope<'_>,
    ) -> Result<(), ApplyError> {
        Ok(shared::apply_stale_turn(store, proof, scope).await?)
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
        Ok(shared::apply(store, source, previous, next, mutation, authority, scope).await?)
    }
}

#[cfg(test)]
use cma_core_store::agent_log_segments::{
    conversation::{identity, prepare_mutation, result_digest},
    writer_plan::AppendCapacity,
};
#[cfg(test)]
use mongodb::bson::doc;

#[cfg(test)]
#[path = "conversation_tests.rs"]
mod tests;

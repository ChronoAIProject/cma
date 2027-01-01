//! Lend the steps of a conversation write and the state of this process to Core Store.

use cma_core_store::{
    agent_log_segments::{
        conversation::{adoption::PreflightWork, checkpoint::CheckpointWork, WriterOwnership},
        TransactionLogError,
    },
    conversation_admission::ConversationAuthority,
    conversation_commit::{ConversationCommitPort, Held, StoredChange},
    conversation_publication::TurnPublicationPort,
    conversation_receipt_replay::readback::LedgerError,
};
use cma_operation_runner::agent_ownership::member_admission::MemberAdmission;
use futures_util::future::BoxFuture;
use layer2_core::{
    resource_access::{ResourceAccessSnapshot, ResourceTarget},
    sandbox::{
        agent_io::CommandDispatch,
        binding::BindingConversationAuthority,
        store::{AgentConversationMutation, SandboxStoreError},
        Agent, Sandbox,
    },
    AgentId,
};
use mongodb::{bson::Document, error::Error, ClientSession};

use super::super::{
    agent_log_segments::{
        conversation::{self as scoped, applied, settled},
        source_keys::CmaReadPort,
    },
    resource_access::{read_execution_snapshot, read_inventory_policy, ReadError},
    sandbox_events::TransactionEventError,
    sandbox_mongo::MongoSandboxStore,
};

impl ConversationAuthority for MongoSandboxStore {
    async fn read_access(
        &self,
        target: &ResourceTarget,
        session: &mut ClientSession,
    ) -> Result<Option<ResourceAccessSnapshot>, Error> {
        match read_execution_snapshot(self, target, session).await {
            Ok(snapshot) => Ok(Some(snapshot)),
            Err(ReadError::Domain(_)) => Ok(None),
            Err(ReadError::Driver(error)) => Err(error),
        }
    }

    async fn fence_binding(
        &self,
        proof: Option<&BindingConversationAuthority>,
        session: &mut ClientSession,
    ) -> Result<(), TransactionLogError> {
        let fenced = self.bindings.conversation_authority(proof, session);
        Ok(fenced.await?)
    }

    async fn check_credit(
        &self,
        sandbox: &Sandbox,
        session: &mut ClientSession,
    ) -> Result<(), TransactionLogError> {
        let checked = self.check_cached_credit(session, sandbox).await;
        checked
            .map_err(TransactionLogError::Driver)?
            .map_err(TransactionLogError::Domain)
    }

    async fn record_saved(
        &self,
        sandbox: &Sandbox,
        previous_revision: u64,
        session: &mut ClientSession,
    ) -> Result<(), TransactionLogError> {
        let saved = crate::store::sandbox_usage::save::record_saved;
        saved(self, session, sandbox, previous_revision)
            .await
            .map_err(|error| match error {
                TransactionEventError::Domain(error) => TransactionLogError::Domain(error),
                TransactionEventError::Driver(error) => TransactionLogError::Driver(error),
            })
    }

    fn read_sandbox(row: &Document) -> Result<Sandbox, SandboxStoreError> {
        super::super::sandboxes::read_sandbox(row)
    }

    fn is_personal(policy: &Document, sandbox: &Sandbox) -> Result<bool, SandboxStoreError> {
        read_inventory_policy(policy)
            .and_then(|policy| policy.personal_owner_of(sandbox))
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
    }

    fn replacement_fields(sandbox: &Sandbox) -> Result<Document, SandboxStoreError> {
        super::super::sandboxes::sandbox_replacement_fields(sandbox)
    }
}

impl TurnPublicationPort for MongoSandboxStore {
    async fn apply_budget(
        &self,
        current: &Agent,
        mutation: &AgentConversationMutation,
        session: &mut ClientSession,
    ) -> Result<(), TransactionLogError> {
        let staged = crate::store::budget::apply(self, current, mutation, session);
        staged.await.map_err(applied)
    }

    async fn answer_accepted(
        &self,
        current: &Agent,
        session: &mut ClientSession,
    ) -> Result<bool, TransactionLogError> {
        let accepted = crate::store::guild_launch::start::answerable(self, current, session);
        accepted.await.map_err(settled)
    }

    async fn require_first_message(
        &self,
        current: &Agent,
        mutation: &AgentConversationMutation,
        session: &mut ClientSession,
    ) -> Result<(), TransactionLogError> {
        crate::store::trigger_first_messages::require_mutation(self, current, mutation, session)
            .await
            .map_err(TransactionLogError::Domain)
    }

    async fn bind_command(
        &self,
        current: &Agent,
        latest_turn: Option<u64>,
        mutation: &AgentConversationMutation,
        session: &mut ClientSession,
    ) -> Result<Option<CommandDispatch>, TransactionLogError> {
        crate::store::agent_commands::binding::bind(self, current, latest_turn, mutation, session)
            .await
            .map_err(settled)
    }
}

impl ConversationCommitPort for MongoSandboxStore {
    type Reads = CmaReadPort;

    fn checkpoint_work(&self) -> CheckpointWork<'_, Self, CmaReadPort> {
        scoped::checkpoint::checkpoint_work(self)
    }

    fn adoption_work(&self) -> (bool, PreflightWork<Self>) {
        (
            self.segment_adoption_enabled,
            scoped::adoption::preflight_work(),
        )
    }

    fn writer_ownership(&self) -> WriterOwnership<Self> {
        scoped::writer_ownership(self)
    }

    fn ledger_error(&self) -> LedgerError {
        crate::store::agent_commands::binding::domain_error
    }

    fn member_admission(&self) -> Option<&MemberAdmission> {
        self.member_write_admission()
    }

    fn owner_member(&self, agent: &AgentId) -> Option<String> {
        self.admitted_owner_member(agent)
    }

    fn prepare_log<'a>(&'a self, agent: &'a AgentId) -> BoxFuture<'a, ()> {
        Box::pin(self.prepare_fleet_log(agent))
    }

    fn lock_writer<'a, 's: 'a>(&'s self, agent: &'a AgentId) -> BoxFuture<'a, Held<'s>> {
        Box::pin(async move { Box::new(self.agent_writes.lock(agent).await) as Held<'s> })
    }

    fn lock_platform<'a, 's: 'a>(
        &'s self,
        mutation: &'a AgentConversationMutation,
    ) -> BoxFuture<'a, Held<'s>> {
        Box::pin(
            async move { Box::new(self.conversation_platform_guard(mutation).await) as Held<'s> },
        )
    }

    fn announce(&self, stored: StoredChange<'_>) {
        crate::telemetry::work::admission_writer_committed(
            stored.agent,
            stored.previous_revision,
            stored.logs,
            stored.writer,
            stored.confirmation,
        );
        crate::telemetry::work::published(stored.logs, stored.confirmation);
        if let Some(ended) = stored.ended {
            let _ = self.agent_turn_terminal.send(ended.agent_id.clone());
        }
    }
}

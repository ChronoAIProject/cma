//! Lend the steps of a conversation write to Core Store, and prove a repeated checkpoint.

use cma_core_store::{
    agent_log_segments::TransactionLogError, conversation_admission::ConversationAuthority,
    conversation_publication::TurnPublicationPort,
};
use layer2_core::{
    resource_access::{ResourceAccessSnapshot, ResourceTarget},
    sandbox::{
        agent_io::CommandDispatch,
        binding::BindingConversationAuthority,
        store::{AgentConversationMutation, SandboxStoreError},
        Agent, Sandbox,
    },
};
use mongodb::{bson::Document, error::Error, ClientSession};

use super::super::{
    agent_log_segments::conversation::{applied, settled},
    resource_access::{read_execution_snapshot, read_inventory_policy, ReadError},
    sandbox_events::TransactionEventError,
    sandbox_mongo::MongoSandboxStore,
};

pub(super) use cma_core_store::conversation_admission::require_current;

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

pub(super) async fn require_current_replay(
    store: &MongoSandboxStore,
    id: &layer2_core::ids::AgentId,
    authority: Option<super::publication::ReplayAuthority<'_>>,
    owner: Option<&layer2_core::agent_ownership::OwnershipToken>,
    next: &layer2_core::sandbox::store::AgentMessageCheckpoint,
) -> Result<(), SandboxStoreError> {
    use crate::store::agent_log_segments::conversation as scoped;
    use crate::store::agent_ownership::admission::{store_deadline, AdmittedOpenError};
    use crate::store::sandbox_mongo::{is_transient, TRANSACTION_ATTEMPTS};
    use crate::store::transaction_terminal::with_member_permit;

    if authority.is_none() && store.agent_ownership.is_none() {
        return Ok(());
    }
    let member = owner
        .map(|owner| owner.instance_id.clone())
        .or_else(|| store.admitted_owner_member(id));
    let unavailable =
        |error: mongodb::error::Error| SandboxStoreError::Unavailable(error.to_string());
    let mut last_transient = None;
    for attempt in 0..TRANSACTION_ATTEMPTS {
        super::contention::backoff(attempt).await;
        let (mut session, admission) = match store
            .open_admitted_session(
                member.as_deref(),
                store_deadline(),
                "agent_checkpoint_replay",
            )
            .await
        {
            Ok(opened) => opened,
            Err(AdmittedOpenError::Timeout) => {
                return Err(SandboxStoreError::Unavailable(
                    "member write admission deadline exceeded".into(),
                ));
            }
            Err(AdmittedOpenError::Driver(error)) if is_transient(&error) => {
                last_transient = Some(error.to_string());
                continue;
            }
            Err(AdmittedOpenError::Driver(error)) => return Err(unavailable(error)),
        };
        let proof =
            scoped::require_checkpoint_writer(store, (id, owner), authority, next, &mut session);
        match with_member_permit(admission, proof).await {
            Ok(()) => return Ok(()),
            Err(TransactionLogError::Domain(error)) => return Err(error),
            Err(TransactionLogError::Driver(error)) if is_transient(&error) => {
                last_transient = Some(error.to_string());
            }
            Err(TransactionLogError::Driver(error)) => return Err(unavailable(error)),
        }
    }
    Err(super::contention::exhausted(last_transient))
}

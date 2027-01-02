use super::*;
use cma_operation_runner::fenced_timeout::turn_binding_authority::{
    turn_binding_fence, turn_binding_read, turn_binding_source, BindingFence, BindingFenceStep,
    BindingRead, BindingReadStep, BindingRoute, BindingSource,
};
use layer2_core::sandbox::binding::BindingConversationAuthority;
use mongodb::ClientSession;

pub(in crate::store) enum FenceError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}
impl From<SandboxStoreError> for FenceError {
    fn from(error: SandboxStoreError) -> Self {
        Self::Domain(error)
    }
}
impl From<mongodb::error::Error> for FenceError {
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}

impl BindingCollections {
    // formal: blocked — Re-read the original parent reset state only for fresh bound input. | MongoDB read and reset decoding | cma_operation_runner::fenced_timeout::turn_binding_authority::turn_binding_fence | store::sandbox_mongo_integration_tests::command_ledger_tests::execution_tests::binding_execution::binding_retirement_and_rotation_fence_admission_and_dispatch_transactions
    pub(in crate::store) async fn current_input(
        &self,
        request: &layer2_core::sandbox::agent_io::CommandReservation,
        session: &mut ClientSession,
    ) -> Result<(), FenceError> {
        let proof = request.binding.as_ref();
        let event = request.envelope.command.external_event();
        if turn_binding_fence(BindingFence::Input {
            continuation: request.envelope.continuation.is_some(),
            proof: proof.is_some(),
            external_event: event.is_some(),
        }) == BindingFenceStep::CheckReset
        {
            let proof = proof.expect("fresh bound input supplies a proof");
            let event = event.expect("fresh bound input supplies an event");
            // conversation_authority has already written this parent in this transaction.
            let row = self
                .records
                .find_one(doc! {"_id": &proof.binding.binding_id})
                .session(&mut *session)
                .await?
                .ok_or(SandboxStoreError::Conflict)?;
            super::reset::read_state(&row)?.require_input(proof, event)?;
        }
        Ok(())
    }

    /// Requeue bookkeeping only: current binding/conversation must still own this command.
    // formal: blocked — Read the binding before the exact stored conversation and return only the qualified command proof. | MongoDB reads and record decoding | cma_operation_runner::fenced_timeout::turn_binding_authority::{turn_binding_source,turn_binding_read} | store::sandbox_mongo_integration_tests::command_ledger_tests::execution_tests::binding_execution::media_continuation_tests::media_continuation_retirement_or_stop_fences_requeue_and_revocation_blocks_retry
    pub(in crate::store) async fn continuation_retry_proof(
        &self,
        envelope: &layer2_core::sandbox::agent_io::AgentCommandEnvelope,
        session: &mut ClientSession,
    ) -> Result<Option<BindingConversationAuthority>, FenceError> {
        let authority = &envelope.authorization.authority_id;
        let BindingRoute::ReadBinding(offset) =
            turn_binding_source(BindingSource::Retry(authority.as_bytes()))
        else {
            return Ok(None);
        };
        let id = &authority[offset..];
        self.safety.require_associations()?;
        let binding = self
            .records
            .find_one(doc! {"_id":id})
            .session(&mut *session)
            .await?
            .map(read_binding)
            .transpose();
        let binding = match turn_binding_read(BindingRead::Provider(binding)) {
            BindingReadStep::ReadConversation(binding) => binding,
            BindingReadStep::NoRetry => return Ok(None),
            BindingReadStep::Error(error) => return Err(error.into()),
            _ => unreachable!("only the binding was read"),
        };
        let conversation = self
            .conversations
            .find_one(doc! {
                "binding_id": id,
                "generation": integer(binding.generation)?,
                "record.agent_id": envelope.agent_id.as_str(),
            })
            .session(&mut *session)
            .await?
            .map(read_conversation)
            .transpose();
        let conversation = match turn_binding_read(BindingRead::Conversation(conversation)) {
            BindingReadStep::CheckCommand(conversation) => conversation,
            BindingReadStep::NoRetry => return Ok(None),
            BindingReadStep::Error(error) => return Err(error.into()),
            _ => unreachable!("only the conversation was read"),
        };
        let proof = BindingConversationAuthority { binding, conversation };
        let checked = proof.require_command(envelope);
        match turn_binding_read(BindingRead::Proof(proof, checked)) {
            BindingReadStep::Retry(proof) => Ok(Some(proof)),
            BindingReadStep::NoRetry => Ok(None),
            _ => unreachable!("the exact command proof was just checked"),
        }
    }

    // formal: blocked — Read the same-session parent and conversation only after the exact parent fence. | MongoDB writes and reads | cma_operation_runner::fenced_timeout::turn_binding_authority::turn_binding_fence | store::sandbox_mongo_integration_tests::command_ledger_tests::execution_tests::binding_execution::binding_retirement_and_rotation_fence_admission_and_dispatch_transactions
    pub(in crate::store) async fn conversation_authority(
        &self,
        proof: Option<&BindingConversationAuthority>,
        session: &mut ClientSession,
    ) -> Result<(), FenceError> {
        if turn_binding_fence(BindingFence::Proof { supplied: proof.is_some() })
            == BindingFenceStep::Skip
        {
            return Ok(());
        }
        let proof = proof.expect("a binding proof is present");
        self.safety.require_associations()?;
        // Conversation CAS, retirement and key replacement all write this
        // parent, making the observation serializable with the command effect.
        let result = self
            .records
            .update_one(
                doc! { "_id": &proof.binding.binding_id,
                "revision": integer(proof.binding.revision)?,
                "document_schema_version": DOCUMENT_SCHEMA_VERSION },
                doc! { "$inc": { "admission_fence": 1_i64 } },
            )
            .session(&mut *session)
            .await?;
        if turn_binding_fence(BindingFence::ParentWrite(result.matched_count))
            != BindingFenceStep::ReadProvider
        {
            return Err(SandboxStoreError::Conflict.into());
        }
        let binding = self
            .records
            .find_one(doc! {"_id": &proof.binding.binding_id})
            .session(&mut *session)
            .await?
            .map(read_binding)
            .transpose()?;
        if turn_binding_fence(BindingFence::Provider { found: binding.is_some() })
            != BindingFenceStep::ReadConversation
        {
            return Err(SandboxStoreError::Conflict.into());
        }
        let key =
            layer2_core::sandbox::binding::store::conversation_storage_key(&proof.conversation);
        let conversation = self
            .conversations
            .find_one(doc! {"_id": key})
            .session(&mut *session)
            .await?
            .map(read_conversation)
            .transpose()?;
        if turn_binding_fence(BindingFence::Conversation { found: conversation.is_some() })
            != BindingFenceStep::Validate
        {
            return Err(SandboxStoreError::Conflict.into());
        }
        proof.require_current(
            binding.as_ref().expect("the binding was read"),
            conversation.as_ref().expect("the conversation was read"),
        )?;
        Ok(())
    }
}

impl From<FenceError> for crate::store::agent_commands::ApplyError {
    fn from(error: FenceError) -> Self {
        use layer2_core::sandbox::agent_io::CommandLedgerError;
        match error {
            FenceError::Driver(error) => Self::Driver(error),
            FenceError::Domain(SandboxStoreError::Unavailable(_)) => {
                Self::Domain(CommandLedgerError::Unavailable)
            }
            FenceError::Domain(SandboxStoreError::Corrupt(_)) => {
                Self::Domain(CommandLedgerError::Corrupt)
            }
            FenceError::Domain(_) => Self::Domain(CommandLedgerError::Conflict),
        }
    }
}
impl From<FenceError> for crate::store::agent_conversation_store::ApplyError {
    fn from(error: FenceError) -> Self {
        match error {
            FenceError::Driver(error) => Self::Driver(error),
            FenceError::Domain(error) => Self::Domain(error),
        }
    }
}
impl From<FenceError> for crate::store::sandbox_transactions::ApplyError {
    fn from(error: FenceError) -> Self {
        match error {
            FenceError::Driver(error) => Self::Driver(error),
            FenceError::Domain(error) => Self::Domain(error),
        }
    }
}

pub(in crate::store) fn command_fence_error(
    error: FenceError,
) -> crate::store::agent_commands::ApplyError {
    error.into()
}

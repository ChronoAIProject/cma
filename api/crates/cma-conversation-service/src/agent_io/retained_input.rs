//! Authorized immutable input lookup before an interface applies current policy.
use crate::external_event_read_policy::retained_event_record;
use layer2_core::{
    AgentId,
    resource_access::{CallerContext, ResourceTarget},
    sandbox::{
        AgentOperationKind,
        agent_io::{
            AgentCommand, AgentCommandService, CommandAdmissionError, CommandLedgerError,
            RetainedInputEffects, command_key_digest,
        },
    },
};
use std::time::SystemTime;

pub struct RetainedInputReader<'a>(RetainedInputEffects<'a>);

impl<'a> RetainedInputReader<'a> {
    // formal: no decision — Borrow the installed command service for retained input reads.
    pub fn new(commands: &'a AgentCommandService) -> Self {
        Self(commands.retained_input_effects())
    }

    /// Read an admitted message under the current binding's exact key scope.
    /// The interface must compare its complete reconstructed request before replay.
    // formal: core — Require the exact binding proof before reading by immutable key. | crate::external_event_read_policy::retained_event_record
    pub async fn retained_binding_message(
        &self,
        context: &CallerContext,
        credential: &str,
        agent_id: &AgentId,
        key: &str,
    ) -> Result<Option<AgentCommand>, CommandAdmissionError> {
        let target = ResourceTarget::Agent {
            agent_id: agent_id.clone(),
        };
        let authorized = self
            .0
            .authorize(context, credential, &target, SystemTime::now())
            .await?;
        let proof = retained_event_record(authorized.binding_authority())
            .map_err(|()| CommandLedgerError::NotFound)?;
        let authority = proof.command_authority();
        let scope = authority.idempotency_scope(agent_id, AgentOperationKind::SendMessage);
        let key = command_key_digest(key)?;
        let result = self.0.read(&authorized, &scope, &key).await;
        self.0.fence(&authorized, &target).await?;
        let Some(record) = result? else {
            return Ok(None);
        };
        record.validate()?;
        proof.require_command(&record.receipt.envelope)?;
        Ok(Some(record.receipt.envelope.command))
    }
}

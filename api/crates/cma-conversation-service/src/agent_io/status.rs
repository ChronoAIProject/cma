use crate::command_status_rules::{
    CommandReadFailure, ImmutableCommandReceipt, command_receipt_identity, command_status_owner,
    concealed_command_read_stage, immutable_command_receipt, personal_command_review,
};
use crate::external_event_read_policy::retained_event_record;
use layer2_core::{
    account_deletion::OpeningAccountStanding,
    ids::{AgentCommandId, AgentResponseId},
    resource_access::{AccessError, AuthorizedResource, CallerContext, ResourceAccessError, ResourceTarget},
    sandbox::agent_io::{
        AdmittedAgentCommand, AgentCommandService, CommandAdmissionError, CommandLedgerError,
        CommandProjectionView, CommandStatusEffects, CommandStatusView,
    },
};

pub struct CommandStatusReader<'a>(CommandStatusEffects<'a>);

impl<'a> CommandStatusReader<'a> {
    // formal: no decision — Borrow the original command Store and read effects.
    pub fn new(commands: &'a AgentCommandService) -> Self {
        Self(commands.command_status_effects())
    }

    // formal: core — Require the exact retained command and show review only to its personal owner. | crate::command_status_rules::personal_command_review
    pub async fn command_status(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        id: &AgentCommandId,
    ) -> Result<CommandStatusView, CommandAdmissionError> {
        let record = retained_event_record(self.0.command(id).await?)
            .map_err(|()| CommandLedgerError::NotFound)?;
        if !command_receipt_identity(id.as_str(), Some(record.receipt.envelope.command_id.as_str())) {
            return Err(CommandLedgerError::Corrupt.into());
        }
        let (record, review_required) = self.authorized_record(context, credential, record).await?;
        Ok(CommandStatusView {
            review_required: personal_command_review(
                &record.receipt.envelope.owner,
                &context.caller.subject,
                review_required,
            ),
            ..CommandStatusView::from_record(&record)
        })
    }

    // formal: core — Qualify the exact command before returning its original projection. | crate::command_status_rules::command_receipt_identity
    pub async fn command_projection(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        id: &AgentCommandId,
    ) -> Result<CommandProjectionView, CommandAdmissionError> {
        let record = retained_event_record(self.0.command(id).await?)
            .map_err(|()| CommandLedgerError::NotFound)?;
        if !command_receipt_identity(id.as_str(), Some(record.receipt.envelope.command_id.as_str())) {
            return Err(CommandLedgerError::Corrupt.into());
        }
        let (record, _) = self.authorized_record(context, credential, record).await?;
        Ok(CommandProjectionView {
            status: CommandStatusView::from_record(&record),
            operation_sequence: record
                .work
                .dispatch
                .as_ref()
                .map(|value| value.operation_sequence),
        })
    }

    // formal: no decision — Return the original qualified response and retained review bit.
    pub async fn response_status(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        id: &AgentResponseId,
    ) -> Result<CommandStatusView, CommandAdmissionError> {
        let record = self.response_record(id).await?;
        let (record, review_required) = self.authorized_record(context, credential, record).await?;
        Ok(CommandStatusView {
            review_required,
            ..CommandStatusView::from_record(&record)
        })
    }

    /// A read can report a caller-wide dependency failure before inspecting a
    /// Response. Resource-specific failures remain concealed until the live
    /// history policy establishes access to the receipt.
    // formal: no decision — Check current caller standing, retain concealment through qualification, and return the original record after its fence.
    pub async fn response_read_status(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        id: &AgentResponseId,
        opening: Option<&OpeningAccountStanding>,
    ) -> Result<CommandStatusView, CommandAdmissionError> {
        self.0.authorize_caller(context, opening).await?;
        let record = self
            .response_record(id)
            .await
            .map_err(conceal_read_failure)?;
        let (target, authorized) = self
            .authorize_record(context, credential, &record, opening)
            .await
            .map_err(conceal_read_failure)?;
        let (record, review_required) = self
            .read_authorized_record(record, &target, &authorized)
            .await?;
        Ok(CommandStatusView {
            review_required,
            ..CommandStatusView::from_record(&record)
        })
    }

    // formal: core — Require the original response identity before releasing the retained record. | crate::command_status_rules::command_receipt_identity
    async fn response_record(
        &self,
        id: &AgentResponseId,
    ) -> Result<AdmittedAgentCommand, CommandAdmissionError> {
        let record = retained_event_record(self.0.response(id).await?)
            .map_err(|()| CommandLedgerError::NotFound)?;
        if !command_receipt_identity(id.as_str(), record.receipt.response_id.as_ref().map(AgentResponseId::as_str)) {
            return Err(CommandLedgerError::Corrupt.into());
        }
        Ok(record)
    }

    // formal: no decision — Authorize the original record and forward that result into its current read.
    async fn authorized_record(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        original: AdmittedAgentCommand,
    ) -> Result<(AdmittedAgentCommand, bool), CommandAdmissionError> {
        let (target, authorized) = self
            .authorize_record(context, credential, &original, None)
            .await?;
        self.read_authorized_record(original, &target, &authorized)
            .await
    }

    // formal: core — Carry the original target and require its exact retained owner. | crate::command_status_rules::command_status_owner
    async fn authorize_record(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        original: &AdmittedAgentCommand,
        opening: Option<&OpeningAccountStanding>,
    ) -> Result<(ResourceTarget, AuthorizedResource), CommandAdmissionError> {
        original.validate()?;
        let target = ResourceTarget::Agent {
            agent_id: original.receipt.envelope.agent_id.clone(),
        };
        let authorized = self.0.authorize_record(context, credential, &target, opening).await?;
        let current_owner = authorized.snapshot.scope(&target).map_err(ResourceAccessError::from)?.owner;
        if !command_status_owner(&original.receipt.envelope.owner, &current_owner) {
            return Err(CommandLedgerError::NotFound.into());
        }
        Ok((target, authorized))
    }

    // formal: core — Fence every saved read result before checking and releasing the same immutable receipt. | crate::command_status_rules::immutable_command_receipt
    async fn read_authorized_record(
        &self,
        original: AdmittedAgentCommand,
        target: &ResourceTarget,
        authorized: &AuthorizedResource,
    ) -> Result<(AdmittedAgentCommand, bool), CommandAdmissionError> {
        let result = self.0.read_record(authorized, &original.receipt.envelope.command_id).await;
        self.0.fence(authorized, target).await?;
        let (current, review_required) = retained_event_record(result??)
            .map_err(|()| CommandLedgerError::NotFound)?;
        current.validate()?;
        if !immutable_command_receipt(
            ImmutableCommandReceipt {
                record: &original.receipt,
                key: &original.key_sha256,
                turn: original.target_turn,
            },
            ImmutableCommandReceipt {
                record: &current.receipt,
                key: &current.key_sha256,
                turn: current.target_turn,
            },
            |original, current| current == original,
        ) {
            return Err(CommandLedgerError::Corrupt.into());
        }
        Ok((current, review_required))
    }
}

// formal: core — Keep the original concealed NotFound and log only its checked fixed stage. | crate::command_status_rules::concealed_command_read_stage
fn conceal_read_failure(error: CommandAdmissionError) -> CommandAdmissionError {
    let reason = match error {
        CommandAdmissionError::Ledger(CommandLedgerError::NotFound)
        | CommandAdmissionError::Access(ResourceAccessError::Access(AccessError::NotFound)) =>
            CommandReadFailure::Absent,
        CommandAdmissionError::Access(ResourceAccessError::Access(AccessError::Forbidden)) =>
            CommandReadFailure::Forbidden,
        CommandAdmissionError::Access(ResourceAccessError::Membership(_)) =>
            CommandReadFailure::Membership,
        CommandAdmissionError::Access(_) => CommandReadFailure::OtherAccess,
        _ => CommandReadFailure::OtherCommand,
    };
    if let Some(stage) = concealed_command_read_stage(reason) {
        tracing::debug!(stage, "Response read access could not be established");
    }
    CommandLedgerError::NotFound.into()
}

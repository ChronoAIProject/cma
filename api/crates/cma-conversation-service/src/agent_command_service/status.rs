use super::*;
use layer2_core::account_deletion::OpeningAccountStanding;

impl AgentCommandService {
    pub async fn command_status(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        id: &AgentCommandId,
    ) -> Result<CommandStatusView, CommandAdmissionError> {
        let record = bounded(self.store.get_command(id))
            .await??
            .ok_or(CommandLedgerError::NotFound)?;
        if &record.receipt.envelope.command_id != id {
            return Err(CommandLedgerError::Corrupt.into());
        }
        let (record, review_required) = self.authorized_record(context, credential, record).await?;
        let personal_owner = matches!(&record.receipt.envelope.owner,
            AgentOwner::Person { subject } if subject == &context.caller.subject);
        Ok(CommandStatusView {
            review_required: review_required && personal_owner,
            ..CommandStatusView::from_record(&record)
        })
    }

    pub async fn command_projection(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        id: &AgentCommandId,
    ) -> Result<CommandProjectionView, CommandAdmissionError> {
        let record = bounded(self.store.get_command(id))
            .await??
            .ok_or(CommandLedgerError::NotFound)?;
        if &record.receipt.envelope.command_id != id {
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
    pub async fn response_read_status(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        id: &AgentResponseId,
        opening: Option<&OpeningAccountStanding>,
    ) -> Result<CommandStatusView, CommandAdmissionError> {
        bounded(self.access.authorize_read_caller(context, opening)).await??;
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

    async fn response_record(
        &self,
        id: &AgentResponseId,
    ) -> Result<AdmittedAgentCommand, CommandAdmissionError> {
        let record = bounded(self.store.get_response_command(id))
            .await??
            .ok_or(CommandLedgerError::NotFound)?;
        if record.receipt.response_id.as_ref() != Some(id) {
            return Err(CommandLedgerError::Corrupt.into());
        }
        Ok(record)
    }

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
        let capability = ResourceCapability::ViewHistory;
        let authorized = bounded(self.access.authorize_for_purpose_with_opening_standing(
            context,
            credential,
            &target,
            capability,
            AccessPurpose::Read,
            opening,
        ))
        .await??;
        if original.receipt.envelope.owner
            != authorized
                .snapshot
                .scope(&target)
                .map_err(ResourceAccessError::from)?
                .owner
        {
            return Err(CommandLedgerError::NotFound.into());
        }
        Ok((target, authorized))
    }

    async fn read_authorized_record(
        &self,
        original: AdmittedAgentCommand,
        target: &ResourceTarget,
        authorized: &AuthorizedResource,
    ) -> Result<(AdmittedAgentCommand, bool), CommandAdmissionError> {
        let capability = ResourceCapability::ViewHistory;
        let result = self
            .with_authority_bound(
                authorized,
                capability,
                self.store
                    .get_command_for_read(&original.receipt.envelope.command_id),
            )
            .await;
        self.fence(authorized, target, capability).await?;
        let (current, review_required) = result??.ok_or(CommandLedgerError::NotFound)?;
        current.validate()?;
        if current.receipt != original.receipt
            || current.key_sha256 != original.key_sha256
            || current.target_turn != original.target_turn
        {
            return Err(CommandLedgerError::Corrupt.into());
        }
        Ok((current, review_required))
    }
}

fn conceal_read_failure(error: CommandAdmissionError) -> CommandAdmissionError {
    if !matches!(
        error,
        CommandAdmissionError::Ledger(CommandLedgerError::NotFound)
            | CommandAdmissionError::Access(ResourceAccessError::Access(
                AccessError::NotFound | AccessError::Forbidden
            ))
    ) {
        let stage = match error {
            CommandAdmissionError::Access(ResourceAccessError::Membership(_)) => "membership",
            CommandAdmissionError::Access(_) => "resource_access",
            _ => "command_read",
        };
        tracing::debug!(stage, "Response read access could not be established");
    }
    CommandLedgerError::NotFound.into()
}

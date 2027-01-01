use super::{
    admission_rules::{own_command, same_owner},
    reading_rules::{named_response, same_read, shows_review, ReadKey},
    record::{expected_absence, owner},
    *,
};
use crate::agent_command_worker::same_receipt;
use layer2_core::account_deletion::OpeningAccountStanding;

impl AgentCommandService {
    // formal: core — Show the status of one command under the current history access. | AgentCommandStore | The review is shown only to the person who owns the command. Also decided by agent_command_service::admission_rules::own_command. | agent_command_service::reading_rules::shows_review
    pub async fn command_status(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        id: &AgentCommandId,
    ) -> Result<CommandStatusView, CommandAdmissionError> {
        let record = bounded(self.store.get_command(id))
            .await??
            .ok_or(CommandLedgerError::NotFound)?;
        if !own_command(record.receipt.envelope.command_id.as_str(), id.as_str()) {
            return Err(CommandLedgerError::Corrupt.into());
        }
        let (record, review_required) = self.authorized_record(context, credential, record).await?;
        Ok(CommandStatusView {
            review_required: shows_review(
                review_required,
                owner(&record.receipt.envelope.owner),
                context.caller.subject.as_str(),
            ),
            ..CommandStatusView::from_record(&record)
        })
    }

    // formal: core — Show the status and the operation of one command. | AgentCommandStore | The record is authorized before it is shown. | agent_command_service::admission_rules::own_command
    pub async fn command_projection(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        id: &AgentCommandId,
    ) -> Result<CommandProjectionView, CommandAdmissionError> {
        let record = bounded(self.store.get_command(id))
            .await??
            .ok_or(CommandLedgerError::NotFound)?;
        if !own_command(record.receipt.envelope.command_id.as_str(), id.as_str()) {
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

    // formal: no decision — Read the response, authorize it, then show its status.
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
    // formal: no decision — Report a failure of the caller first, and conceal every failure before the access is known.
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

    // formal: core — Read the record of one response. | AgentCommandStore | A record of another response is damage. | agent_command_service::reading_rules::named_response
    async fn response_record(
        &self,
        id: &AgentResponseId,
    ) -> Result<AdmittedAgentCommand, CommandAdmissionError> {
        let record = bounded(self.store.get_response_command(id))
            .await??
            .ok_or(CommandLedgerError::NotFound)?;
        if !named_response(
            record.receipt.response_id.as_ref().map(|id| id.as_str()),
            id.as_str(),
        ) {
            return Err(CommandLedgerError::Corrupt.into());
        }
        Ok(record)
    }

    // formal: no decision — Authorize the record, then read it again under that authority.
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

    // formal: core — Authorize the history of the Agent that the record names. | ResourceAccessService | A record of another owner is not found. | agent_command_service::admission_rules::same_owner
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
        let scope = authorized
            .snapshot
            .scope(&target)
            .map_err(ResourceAccessError::from)?;
        if !same_owner(owner(&original.receipt.envelope.owner), owner(&scope.owner)) {
            return Err(CommandLedgerError::NotFound.into());
        }
        Ok((target, authorized))
    }

    // formal: core — Read the record again and compare it with the first one. | ResourceAccessService and AgentCommandStore | The receipt is compared in every field. Any difference is damage. | agent_command_service::reading_rules::same_read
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
        if !same_receipt(&current.receipt, &original.receipt) {
            return Err(CommandLedgerError::Corrupt.into());
        }
        if !same_read(
            ReadKey {
                digest: &original.key_sha256,
                target_turn: original.target_turn,
            },
            ReadKey {
                digest: &current.key_sha256,
                target_turn: current.target_turn,
            },
        ) {
            return Err(CommandLedgerError::Corrupt.into());
        }
        Ok((current, review_required))
    }
}

// formal: blocked — Report every failure as not found. | Errors of their owners | An unexpected failure is logged by its stage before it is concealed. | command_record_names::only_an_absent_or_forbidden_resource_is_expected
fn conceal_read_failure(error: CommandAdmissionError) -> CommandAdmissionError {
    if !expected_absence(&error) {
        let stage = match error {
            CommandAdmissionError::Access(ResourceAccessError::Membership(_)) => "membership",
            CommandAdmissionError::Access(_) => "resource_access",
            _ => "command_read",
        };
        tracing::debug!(stage, "Response read access could not be established");
    }
    CommandLedgerError::NotFound.into()
}

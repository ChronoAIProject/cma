use super::{
    reading_rules::{
        asks_source, read_answer, reads_snapshot, response_review, shows_metadata, ReadAnswer,
    },
    record::{owner, release_interrupted, response as response_view, same_receipt_view, unread},
    *,
};
use layer2_core::sandbox::{
    AgentEventStreamAuthorization, AgentEventStreamHeader, AgentReadError, AgentReadService,
};
use std::collections::BTreeMap;

#[derive(Debug, thiserror::Error)]
pub enum ObservedResponseReadError {
    #[error(transparent)]
    Command(#[from] CommandAdmissionError),
    #[error(transparent)]
    Header(#[from] AgentReadError),
}

impl AgentCommandService {
    // formal: blocked — Return the reading only for the same receipt. | Receipt view of Layer 2 | One different field of the receipt is damage. | command_record_names::a_receipt_view_is_the_same_only_in_every_field
    fn receipt_reading(
        authorization: &AgentEventStreamAuthorization,
        receipt: &CommandReceiptView,
        record: &AdmittedAgentCommand,
    ) -> Result<AgentResponseReading, CommandAdmissionError> {
        let response = receipt
            .response_id
            .as_ref()
            .ok_or(CommandLedgerError::Corrupt)?;
        let reading = Self::reading(authorization, response, record)?;
        if !same_receipt_view(&reading.command.receipt, receipt) {
            return Err(CommandLedgerError::Corrupt.into());
        }
        Ok(reading)
    }

    // The caller must fence the result, including errors, before returning it.
    // formal: core — Read the command of a receipt and say whether it needs a review. | AgentCommandStore | The source is asked only when the answer is still open. Also decided by agent_command_service::reading_rules::asks_source. | agent_command_service::reading_rules::response_review
    async fn read_receipt(
        &self,
        authorization: &AgentEventStreamAuthorization,
        receipt: &CommandReceiptView,
        replay_preflight: bool,
    ) -> Result<(AgentResponseReading, bool), CommandAdmissionError> {
        let (authorized, _, _) = authorization.resource();
        let capability = ResourceCapability::ViewHistory;
        self.with_authority_bound(authorized, capability, async {
            let (record, review_required) = self
                .store
                .get_command_for_read(&receipt.command_id)
                .await?
                .ok_or(CommandLedgerError::NotFound)?;
            let reading = Self::receipt_reading(authorization, receipt, &record)?;
            let same_source = if asks_source(review_required, replay_preflight) {
                Some(self.store.response_source_matches(&record).await?)
            } else {
                None
            };
            Ok::<_, CommandAdmissionError>((reading, response_review(review_required, same_source)))
        })
        .await?
    }

    /// Read the exact command binding and review disposition under current authority.
    // formal: no decision — Read the receipt, fence it, then return its answer or its error.
    pub async fn response_read_disposition(
        &self,
        authorization: &AgentEventStreamAuthorization,
        receipt: &CommandReceiptView,
        replay_preflight: bool,
    ) -> Result<(bool, Option<CommandOutputBinding>), CommandAdmissionError> {
        let (authorized, agent_id, _) = authorization.resource();
        let capability = ResourceCapability::ViewHistory;
        let target = ResourceTarget::Agent {
            agent_id: agent_id.clone(),
        };
        let result = self
            .read_receipt(authorization, receipt, replay_preflight)
            .await;
        self.with_authority_bound(
            authorized,
            capability,
            self.access
                .validate_read_result(authorized, &target, capability),
        )
        .await??;
        let (reading, review) = result?;
        Ok((review, reading.output_binding))
    }

    /// One current history snapshot fences the receipt and provides its log head.
    // formal: core — Return the reading, the head of the log and the review of one receipt. | AgentReadService and AgentCommandStore | A store without a snapshot is read in two steps, and the head is checked before the answer or its error leaves. | agent_command_service::reading_rules::reads_snapshot
    pub async fn response_for_receipt_stream(
        &self,
        reads: &AgentReadService,
        authorization: &AgentEventStreamAuthorization,
        receipt: &CommandReceiptView,
        replay_preflight: bool,
    ) -> Result<(AgentResponseReading, AgentEventStreamHeader, bool), ObservedResponseReadError>
    {
        if reads_snapshot(
            authorization.is_personal_owner(),
            authorization.observing.is_some(),
            replay_preflight,
        ) {
            if let Some(read) = self
                .store
                .receipt_snapshot(&authorization.id, &receipt.command_id)
            {
                let (header, command) =
                    reads.personal_receipt_snapshot(authorization, read).await?;
                let command = command.map_err(CommandAdmissionError::from)?;
                let reading = Self::receipt_reading(authorization, receipt, &command.record)?;
                return Ok((reading, header, command.review_required));
            }
        }
        let result = self
            .read_receipt(authorization, receipt, replay_preflight)
            .await;
        let header = reads.current_event_stream_header(authorization).await?;
        let (reading, review) = result?;
        Ok((reading, header, review))
    }

    /// Observe under an existing nonrenewing history authorization. No request
    /// credential is retained by a stream and no poll renews its membership.
    // formal: blocked — Read a response under the authority that the stream holds. | ResourceAccessService and AgentCommandStore | An interrupted release check is repeated once. The record is used only after the release. | command_record_names::only_an_interrupted_release_is_repeated
    pub async fn response_for_stream(
        &self,
        authorization: &AgentEventStreamAuthorization,
        id: &AgentResponseId,
    ) -> Result<AgentResponseReading, CommandAdmissionError> {
        let (authorized, agent_id, _) = authorization.resource();
        let capability = ResourceCapability::ViewHistory;
        let target = ResourceTarget::Agent {
            agent_id: agent_id.clone(),
        };
        let result = self
            .with_authority_bound(authorized, capability, self.store.get_response_command(id))
            .await;
        self.with_authority_bound(authorized, capability, async {
            let validate = || {
                self.access
                    .validate_read_result(authorized, &target, capability)
            };
            let release = validate().await;
            // An interrupted snapshot can recover within the original read
            // budget. Release still requires fresh authorization evidence.
            if release_interrupted(&release) {
                validate().await
            } else {
                release
            }
        })
        .await??;
        let record = result??.ok_or(CommandLedgerError::NotFound)?;
        Self::reading(authorization, id, &record)
    }
    /// Fresh cohorts can share source records while each subscriber retains its
    /// own current release fence and redaction. The same fresh snapshot that
    /// fences the command lookup supplies the current history header.
    // formal: no decision — Read the shared record, and check the head of the log before the answer or its error leaves.
    pub async fn response_for_observed_stream(
        &self,
        reads: &AgentReadService,
        authorization: &AgentEventStreamAuthorization,
        id: &AgentResponseId,
    ) -> Result<(AgentResponseReading, AgentEventStreamHeader, bool), ObservedResponseReadError>
    {
        let record = reads.observed_command_unreleased(authorization, id).await;
        // Fence both the command result and its errors before exposing them.
        let header = reads.current_event_stream_header(authorization).await?;
        let record = record.map_err(|error| CommandAdmissionError::from(unread(&error)))?;
        Ok((
            Self::reading(authorization, id, &record.record)?,
            header,
            record.review_required,
        ))
    }
    // formal: core — Show one response to the reader. | Command record of Layer 2 | A missing scope is reported with its own error. Also decided by agent_command_service::reading_rules::shows_metadata. | agent_command_service::reading_rules::read_answer
    fn reading(
        authorization: &AgentEventStreamAuthorization,
        id: &AgentResponseId,
        record: &AdmittedAgentCommand,
    ) -> Result<AgentResponseReading, CommandAdmissionError> {
        let (authorized, agent_id, personal) = authorization.resource();
        let target = ResourceTarget::Agent {
            agent_id: agent_id.clone(),
        };
        record.validate()?;
        let scope = authorized.snapshot.scope(&target);
        match read_answer(
            response_view(record),
            id.as_str(),
            agent_id.as_str(),
            scope.as_ref().ok().map(|scope| owner(&scope.owner)),
        ) {
            ReadAnswer::Readable => {}
            ReadAnswer::Damaged => return Err(CommandLedgerError::Corrupt.into()),
            ReadAnswer::Concealed => return Err(CommandLedgerError::NotFound.into()),
            ReadAnswer::Unscoped => {
                scope.map_err(ResourceAccessError::from)?;
                return Err(CommandLedgerError::NotFound.into());
            }
        }
        Ok(AgentResponseReading {
            output_binding: CommandOutputBinding::from_record(record),
            deferred_failure_detail: record
                .receipt
                .envelope
                .continuation
                .as_ref()
                .and(record.work.dispatch.as_ref())
                .map(|dispatch| {
                    deferred_detail(
                        &record.receipt.envelope,
                        dispatch.operation_sequence,
                        dispatch.turn_sequence,
                    )
                }),
            command: CommandStatusView::from_record(record),
            metadata: if shows_metadata(personal, binding_revision(authorized.binding_authority()))
            {
                record.receipt.envelope.response_metadata()
            } else {
                BTreeMap::new()
            },
        })
    }
}

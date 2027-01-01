use super::{
    queue_rules::{continuation_end, source_ended, unpaid_refusal},
    *,
};

impl AgentCommandService {
    /// This separate server interface cannot accept client command metadata as
    /// authority. Store adapters also verify the exact parent in their transaction.
    // formal: core — Admit the continuation of one external event while its source is valid. | ResourceAccessService and AgentCommandStore | The source is checked before the reservation and again after it. Without money only an earlier receipt is returned. Also decided by agent_command_service::queue_rules::source_ended, agent_command_service::queue_rules::unpaid_refusal. | agent_command_service::queue_rules::continuation_end
    pub async fn admit_external_continuation(
        &self,
        context: &CallerContext,
        credential: &str,
        continuation: ExternalEventContinuation,
        text: String,
        source: &dyn CommandSourceGuard,
    ) -> Result<AgentResponseReading, CommandAdmissionError> {
        continuation.validate()?;
        let parent = self
            .store
            .get_command(&continuation.parent_command_id)
            .await?
            .ok_or(CommandLedgerError::NotFound)?;
        parent.validate()?;
        let (authorized, mut request) = self
            .prepare(
                context,
                credential,
                CommandSubmissionSource::Api,
                CommandSubmission {
                    agent_id: parent.receipt.envelope.agent_id.clone(),
                    command: AgentCommand::message(text),
                    idempotency_key: continuation.key(),
                    expected_agent_revision: None,
                    requested_model: None,
                },
            )
            .await?;
        continuation.require_parent(&request.envelope, &parent.receipt)?;
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default();
        let source_end = Duration::from_secs(continuation.source_expires_at as u64);
        SystemTime::UNIX_EPOCH
            .checked_add(source_end)
            .ok_or(CommandLedgerError::Invalid)?;
        if source_ended(source_end.as_nanos(), now.as_nanos()) {
            return Err(CommandAuthorizationError::Revoked.into());
        }
        let admitted = layer2_core::seconds_from_rfc3339(&request.admitted_at)
            .ok_or(CommandLedgerError::Corrupt)?;
        request.queue_deadline = layer2_core::rfc3339_at(
            SystemTime::UNIX_EPOCH
                + Duration::from_secs(continuation_end(source_end.as_secs(), admitted)),
        );
        request.envelope.continuation = Some(continuation);
        let target = ResourceTarget::Agent {
            agent_id: request.envelope.agent_id.clone(),
        };
        source.check(&request.envelope).await?;
        let funding = self.require_model_credit(&request.envelope.command);
        let result = self
            .with_authority_bound(&authorized, ResourceCapability::Interact, async {
                if let Err(error) = funding {
                    let admitted = self
                        .store
                        .get_admitted_command(&request.scope(), &request.key_sha256)
                        .await?;
                    if unpaid_refusal(true, admitted.is_some()) {
                        return Err(CommandAdmissionError::Input(error));
                    }
                    let record = admitted.ok_or(CommandLedgerError::Corrupt)?;
                    return Ok(CommandReservationResult::Existing(Box::new(record)));
                }
                Ok(self.store.reserve_command(request.clone()).await?)
            })
            .await;
        self.fence(&authorized, &target, ResourceCapability::Interact)
            .await?;
        source.check(&request.envelope).await?;
        let record = match result?? {
            CommandReservationResult::Created(r) | CommandReservationResult::Existing(r) => *r,
        };
        let CommandReservationResult::Existing(record) = request.replay(record)? else {
            return Err(CommandLedgerError::Corrupt.into());
        };
        Ok(AgentResponseReading {
            output_binding: CommandOutputBinding::from_record(&record),
            deferred_failure_detail: None,
            command: CommandStatusView::from_record(&record),
            metadata: record.receipt.envelope.response_metadata(),
        })
    }
}

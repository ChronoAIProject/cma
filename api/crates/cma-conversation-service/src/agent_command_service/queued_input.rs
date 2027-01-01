use super::{
    queue_rules::{last_edit, same_edit_scope},
    record::{edit_conflict, edit_scope, known, same_live_scope},
    *,
};

const QUEUED_EDIT_ATTEMPTS: usize = 3;

impl AgentCommandService {
    // formal: core — Replace the text of a queued message, at most three times. | ResourceAccessService and AgentCommandStore | Only an observation that the store has called stale is repeated. Everything but the observation must be the same, and the first deadline is never extended. Also decided by agent_command_service::queue_rules::last_edit, agent_command_service::caller_rules::first_end. | agent_command_service::queue_rules::same_edit_scope
    pub async fn edit_queued_input(
        &self,
        context: &CallerContext,
        credential: &str,
        source: CommandSubmissionSource,
        submission: QueuedInputSubmission,
    ) -> Result<QueuedInputStatusView, QueuedCancellationError> {
        queued_input_fingerprint(&submission.agent_id, &submission.target, &submission.text)?;
        let deadline = tokio::time::Instant::now() + IO_BOUND;
        let edit = CommandSubmission {
            agent_id: submission.agent_id,
            command: AgentCommand::Interrupt,
            idempotency_key: submission.idempotency_key,
            expected_agent_revision: None,
            requested_model: None,
        };
        let (mut authorized, mut command) = tokio::time::timeout_at(
            deadline,
            self.prepare(context, credential, source, edit.clone()),
        )
        .await
        .map_err(|_| CommandLedgerError::Unavailable)??;
        let mut attempt_deadline =
            earlier(command.authority_deadline, Some(deadline)).unwrap_or(deadline);
        command.authority_deadline = Some(attempt_deadline);
        let resource = ResourceTarget::Agent {
            agent_id: edit.agent_id.clone(),
        };
        let capability = ResourceCapability::OperateAgent;
        for attempt in 1..=QUEUED_EDIT_ATTEMPTS {
            let agent = authorized
                .snapshot
                .lineage
                .agent
                .as_ref()
                .ok_or(CommandLedgerError::Corrupt)?;
            let request = QueuedInputReservation {
                text: submission.text.clone(),
                cancellation: QueuedCancellationReservation {
                    target: submission.target.clone(),
                    observed_agent: agent.clone().into(),
                    command: command.clone(),
                },
            };
            request.validate()?;
            let result = tokio::time::timeout_at(
                attempt_deadline,
                self.with_authority_bound(
                    &authorized,
                    capability,
                    self.store.edit_queued_input(request.clone()),
                ),
            )
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
            tokio::time::timeout_at(
                attempt_deadline,
                self.fence(&authorized, &resource, capability),
            )
            .await
            .map_err(|_| CommandLedgerError::Unavailable)??;
            let outcome = result?.inspect_err(|error| {
                if edit_conflict(error) {
                    tracing::info!(attempt, reason = "store_conflict", "Queued edit refused");
                }
            })?;
            match outcome {
                QueuedInputOutcome::NotAdmitted => {
                    return Err(QueuedCancellationError::NotAdmitted);
                }
                QueuedInputOutcome::Applied(value) => {
                    let value =
                        request.replay(value.record, Some(value.binding), value.response)?;
                    return Ok(value.into());
                }
                QueuedInputOutcome::StaleObservation => {
                    if last_edit(attempt, QUEUED_EDIT_ATTEMPTS) {
                        tracing::info!(
                            attempt,
                            reason = "stale_observation_exhausted",
                            "Queued edit refused"
                        );
                        break;
                    }
                    tracing::info!(
                        attempt,
                        reason = "stale_observation",
                        "Refreshing queued edit authorization"
                    );
                }
            }

            // This store outcome proves the transaction stopped before writing.
            // Keep the original edit and refresh only the live observation.
            command.require_current_authority()?;
            let (fresh_authorized, fresh) = tokio::time::timeout_at(
                attempt_deadline,
                self.prepare(context, credential, source, edit.clone()),
            )
            .await
            .map_err(|_| CommandLedgerError::Unavailable)??;
            let lineage = &authorized.snapshot.lineage;
            let fresh_lineage = &fresh_authorized.snapshot.lineage;
            let current = fresh_lineage
                .agent
                .as_ref()
                .ok_or(CommandLedgerError::Corrupt)?;
            let scope_changed = || {
                tracing::info!(
                    attempt,
                    reason = "refresh_scope_changed",
                    "Queued edit refused"
                );
                CommandLedgerError::Conflict
            };
            if !same_edit_scope(
                edit_scope(
                    agent,
                    lineage
                        .workspace
                        .as_ref()
                        .map(|row| row.created_at.as_str()),
                    &command,
                ),
                edit_scope(
                    current,
                    fresh_lineage
                        .workspace
                        .as_ref()
                        .map(|row| row.created_at.as_str()),
                    &fresh,
                ),
            ) {
                return Err(scope_changed().into());
            }
            if !same_live_scope((&authorized, &command), (&fresh_authorized, &fresh)) {
                return Err(scope_changed().into());
            }
            command.expected_agent_revision = fresh.expected_agent_revision;
            command.parent = fresh.parent;
            command.admission_audit = fresh.admission_audit;
            attempt_deadline = earlier(fresh.authority_deadline, Some(attempt_deadline))
                .unwrap_or(attempt_deadline);
            command.authority_deadline = Some(attempt_deadline);
            authorized = fresh_authorized;
        }
        Err(CommandLedgerError::Conflict.into())
    }
}

impl AgentCommandService {
    // formal: core — List the queued messages of an Agent under the current operation access. | ResourceAccessService and AgentCommandStore | The list is fenced before each record is checked against the Agent and its owner. | agent_command_service::caller_rules::known_caller
    pub async fn list_queued_inputs(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        agent_id: &layer2_core::AgentId,
        opening: Option<&layer2_core::account_deletion::OpeningAccountStanding>,
    ) -> Result<Vec<QueuedInputView>, CommandAdmissionError> {
        if !known(context) {
            return Err(CommandLedgerError::NotFound.into());
        }
        let target = ResourceTarget::Agent {
            agent_id: agent_id.clone(),
        };
        let capability = ResourceCapability::OperateAgent;
        let authorized = bounded(self.access.authorize_for_purpose_with_opening_standing(
            context,
            credential,
            &target,
            capability,
            AccessPurpose::Read,
            opening,
        ))
        .await??;
        let result = self
            .with_authority_bound(
                &authorized,
                capability,
                self.store.list_queued_inputs(agent_id),
            )
            .await;
        self.fence(&authorized, &target, capability).await?;
        let agent = authorized
            .snapshot
            .lineage
            .agent
            .as_ref()
            .ok_or(CommandLedgerError::Corrupt)?;
        let owner = authorized
            .snapshot
            .scope(&target)
            .map_err(layer2_core::resource_access::ResourceAccessError::from)?
            .owner;
        let records = result??;
        let now = layer2_core::now_rfc3339();
        let mut values = Vec::new();
        for record in records {
            let response_id = record
                .receipt
                .response_id
                .as_ref()
                .ok_or(CommandLedgerError::Corrupt)?;
            validate_queued_source(agent, &owner, &record, response_id)?;
            values.push(QueuedInputView::for_actor(&record, &context.actor, &now)?);
        }
        Ok(values)
    }
}

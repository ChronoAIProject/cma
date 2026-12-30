use cma_core_store::{
    queued_cancellation_apply::{
        binding, fence_stale_source, revive_receipt_filter,
        rules::{withdrawal_observation, StaleSourceWrite, WithdrawalObservation},
    },
    queued_input_edit::{
        apply_receipt,
        rules::{
            lane_contains, next_order, observe, same_fingerprint, source_advanced,
            ExpectedFingerprint, Observation, QueuedWrite, RetainedFingerprint,
        },
    },
};
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, AgentResponseStatus, CommandAuthorizationAudit,
    CommandAuthorizationEffect, CommandLedgerError, QueuedCancellationOutcome,
    QueuedCancellationReservation,
};
use mongodb::{bson::doc, ClientSession};

use super::super::{audit, lane_records, records, worker_apply, ApplyError};
use super::fences;
use crate::store::sandbox_mongo::{record_bson, MongoSandboxStore};

// formal: core — Execute the transaction effects against the current or exactly retained observation. | queued_cancellation_apply::rules::withdrawal_observation | queued_input_edit::rules::receipt_writes
pub(in crate::store) async fn apply(
    store: &MongoSandboxStore,
    request: &QueuedCancellationReservation,
    session: &mut ClientSession,
) -> Result<QueuedCancellationOutcome, ApplyError> {
    let existing = store
        .agent_commands
        .find_one(
            doc! {"scope": request.command.scope(), "key_sha256": &request.command.key_sha256},
        )
        .session(&mut *session)
        .await?;
    let retained = existing
        .as_ref()
        .map(|document| {
            let record = records::read(document)?;
            request.command.replay(record.clone())?;
            let binding = binding(document)?.ok_or(CommandLedgerError::IdempotencyConflict)?;
            binding.validate(&record)?;
            let expected = request
                .target
                .fingerprint(&request.command.envelope.agent_id)?;
            if !same_fingerprint(
                ExpectedFingerprint(expected.as_str()),
                RetainedFingerprint(binding.request_fingerprint.as_str()),
            ) {
                return Err(CommandLedgerError::IdempotencyConflict);
            }
            Ok::<_, CommandLedgerError>((record, binding))
        })
        .transpose()?;
    let current = fences::current_with_observation(store, request, session, |agent, parent| {
        match withdrawal_observation(
            request.withdrawal_observation_matches(agent, parent),
            retained.is_some(),
            agent.conversation.active_turn.is_some(),
            request.observed_agent.revision,
            agent.revision,
        ) {
            WithdrawalObservation::Current => true,
            WithdrawalObservation::CheckPrior(revision) => {
                let mut prior = agent.clone();
                prior.revision = revision;
                prior == *request.observed_agent
                    && request.withdrawal_observation_matches(&prior, parent)
            }
            WithdrawalObservation::Stale => false,
        }
    })
    .await?;
    let (agent, parent, row, retained) = match observe(current, retained) {
        Observation::Stale => return Err(CommandLedgerError::Conflict.into()),
        Observation::Fresh((agent, parent, row)) => (agent, parent, row, None),
        Observation::Replay((agent, parent, row), receipt) => (agent, parent, row, Some(receipt)),
    };
    if let Some((record, binding)) = retained {
        let response = store
            .agent_commands
            .find_one(doc! {"_id": binding.target.source_command_id.as_str()})
            .session(&mut *session)
            .await?
            .as_ref()
            .map(records::read)
            .transpose()?
            .ok_or(CommandLedgerError::Corrupt)?;
        let result = request.replay(record, Some(binding), response)?;
        let update = crate::store::cancel_output_revisions::withdrawal_update(&row, &agent, true)
            .ok_or(CommandLedgerError::Corrupt)?;
        fences::resources(store, &agent, &parent, Some(update), session).await?;
        return Ok(QueuedCancellationOutcome::Applied(Box::new(result)));
    }
    let mut response = store
        .agent_commands
        .find_one(doc! {"_id": request.target.source_command_id.as_str()})
        .session(&mut *session)
        .await?
        .as_ref()
        .map(records::read)
        .transpose()?
        .ok_or(CommandLedgerError::NotFound)?;
    request.validate_source(&agent, &response)?;
    if source_advanced(request.target.expected_command_revision, response.revision) {
        // A committed source write excludes older in-flight cancellation or
        // dispatch. The source revision can never return to the old intent.
        fence_stale_source(session, |session, step| {
            let (response, agent, parent) = (&response, &agent, &parent);
            async move {
                match step {
                    StaleSourceWrite::Source => fences::source(store, response, session).await?,
                    StaleSourceWrite::Resources => {
                        fences::resources(store, agent, parent, None, session).await?
                    }
                }
                Ok::<_, ApplyError>(session)
            }
        })
        .await?;
        return Ok(QueuedCancellationOutcome::NotAdmitted);
    }
    let document = store
        .agent_command_orders
        .find_one(doc! {"_id": agent.id.as_str()})
        .session(&mut *session)
        .await?
        .ok_or(CommandLedgerError::Corrupt)?;
    let mut lane = lane_records::read(&document, agent.id.as_str())?;
    if !lane_contains(lane.last_order, response.receipt.agent_order) {
        return Err(CommandLedgerError::Corrupt.into());
    }
    let revision = response.revision;
    request.cancel(&mut response, &mut lane)?;
    // Allocate the terminal receipt in the same lane value used for release;
    // writing a stale lane afterward would lose this order or a newer lease.
    lane.last_order = next_order(lane.last_order).ok_or(CommandLedgerError::Corrupt)?;
    let mut record = request
        .command
        .record(lane.last_order, agent.conversation.last_seq, None)?;
    record.status = AgentResponseStatus::Completed;
    let result = request.bind(record, response)?;
    let update = crate::store::cancel_output_revisions::withdrawal_update(&row, &agent, false)
        .ok_or(CommandLedgerError::Corrupt)?;
    apply_receipt(
        (session, Some(update)),
        request.command.admission_audit.as_ref(),
        |(session, mut update), step| {
            let (agent, parent, result, lane) = (&agent, &parent, &result, &lane);
            async move {
                match step {
                    QueuedWrite::Resources => {
                        fences::resources(store, agent, parent, update.take(), session).await?;
                    }
                    QueuedWrite::SourceAndLane => {
                        worker_apply::write(store, &result.response, revision, lane, session)
                            .await?;
                    }
                    QueuedWrite::Audit(evidence) => {
                        audit::append(
                            store,
                            &CommandAuthorizationAudit::new(
                                &result.record,
                                CommandAuthorizationEffect::Admission,
                                vec![evidence.clone()],
                            )?,
                            session,
                        )
                        .await?;
                    }
                    QueuedWrite::Receipt => {
                        let mut document = records::document(&result.record)?;
                        document.insert(
                            "queued_cancellation",
                            record_bson(&result.binding)
                                .map_err(|_| CommandLedgerError::Corrupt)?,
                        );
                        store
                            .agent_commands
                            .insert_one(document)
                            .session(&mut *session)
                            .await?;
                    }
                }
                Ok::<_, ApplyError>((session, update))
            }
        },
    )
    .await?;
    Ok(QueuedCancellationOutcome::Applied(Box::new(result)))
}

// formal: core — Read the exact signed receipt bounds and validate the retained response sidecar. | queued_cancellation_apply::rules::revive_receipt_bounds
pub(in crate::store::agent_commands) async fn validate_revive_cancellation(
    store: &MongoSandboxStore,
    response: &AdmittedAgentCommand,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let envelope = &response.receipt.envelope;
    let filter = revive_receipt_filter(
        envelope.agent_id.as_str(),
        envelope.command_id.as_str(),
        response.receipt.agent_order,
        response.revision,
    )?;
    let receipt = store
        .agent_commands
        .find_one(filter)
        .session(session)
        .await?
        .ok_or(CommandLedgerError::Corrupt)?;
    let cancellation = records::read(&receipt)?;
    let effect = binding(&receipt)?.ok_or(CommandLedgerError::Corrupt)?;
    effect.validate_response(&cancellation, response)?;
    Ok(())
}

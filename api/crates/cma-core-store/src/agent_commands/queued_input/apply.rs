use layer2_core::sandbox::agent_io::{
    CommandLedgerError, QueuedInputBinding, QueuedInputOutcome, QueuedInputReservation,
};
use mongodb::ClientSession;

use super::super::{
    queued_cancellation::{
        receipt_record,
        rules::{same_intent, source_superseded},
        QueuedInputEffects,
    },
    ApplyError,
};
use crate::CoreStore;

const RECEIPT: &str = "queued_input_edit";

impl CoreStore {
    // formal: core — Edit one queued message, or confirm the edit that the same request made before. | MongoDB driver and command ledger | Read the receipt, the observed Agent, the message and its lane in this order, fence the Agent and its parent, then write the message, the lane and the receipt. Every refusal is passed forward; an observation that no longer holds is reported as stale. Also decided by agent_commands::queued_cancellation::rules::same_intent. | agent_commands::queued_cancellation::rules::source_superseded
    pub(super) async fn edit_queued_input_in_session(
        &self,
        effects: &impl QueuedInputEffects,
        request: &QueuedInputReservation,
        session: &mut ClientSession,
    ) -> Result<QueuedInputOutcome, ApplyError> {
        let withdrawal = &request.cancellation;
        let retained: Option<(_, QueuedInputBinding)> = self
            .retained_receipt(&withdrawal.command, RECEIPT, session)
            .await?;
        if let Some((_, binding)) = &retained {
            if !same_intent(&binding.request_fingerprint, &request.fingerprint()?) {
                return Err(CommandLedgerError::IdempotencyConflict.into());
            }
        }
        let Some((agent, parent, _)) = self
            .observed_agent(effects, withdrawal, session, |agent, parent| {
                withdrawal.current_observation_matches(agent, parent)
            })
            .await?
        else {
            return Ok(QueuedInputOutcome::StaleObservation);
        };
        if let Some((record, binding)) = retained {
            let response = self
                .read_command_in_session(&binding.target.source_command_id, session)
                .await?
                .ok_or(CommandLedgerError::Corrupt)?;
            let result = request.replay(record, Some(binding), response)?;
            self.fence_queued_resources(&agent, &parent, None, session)
                .await?;
            return Ok(QueuedInputOutcome::Applied(Box::new(result)));
        }
        let mut response = self
            .read_command_in_session(&withdrawal.target.source_command_id, session)
            .await?
            .ok_or(CommandLedgerError::NotFound)?;
        withdrawal.validate_source(&agent, &response)?;
        if source_superseded(
            withdrawal.target.expected_command_revision,
            response.revision,
        ) {
            self.fence_superseded_source(&agent, &parent, &response, session)
                .await?;
            return Ok(QueuedInputOutcome::NotAdmitted);
        }
        let mut lane = self.source_lane(&agent, &response, session).await?;
        let revision = response.revision;
        request.revise(&mut response, &mut lane)?;
        let record = receipt_record(&withdrawal.command, &agent, &mut lane)?;
        let result = request.bind(record, response)?;
        self.fence_queued_resources(&agent, &parent, None, session)
            .await?;
        self.write_command_and_lane(effects, &result.response, revision, &lane, session)
            .await?;
        self.write_receipt(
            effects,
            &withdrawal.command,
            &result.record,
            (RECEIPT, &result.binding),
            session,
        )
        .await?;
        Ok(QueuedInputOutcome::Applied(Box::new(result)))
    }
}

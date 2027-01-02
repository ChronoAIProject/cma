//! Retry only an exact durable proof that the ordered writer performed no IO.
use super::*;
use cma_operation_runner::fenced_timeout::turn_rules::{
    turn_attempt_history, turn_deferred, AttemptHistory, DeferredAction, DeferredSource, RetainedAttempt, TurnClock,
};
use serde::{Deserialize, Serialize};

pub const SOURCE_DEFERRED_FAILURE: &str = "input_authority_unavailable_before_write";
pub const MAX_DEFERRED_ATTEMPTS: usize = 256;
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeferredCommandAttempt {
    pub dispatch: CommandDispatch,
    pub fingerprint: String,
    pub failure_cursor: u64,
    pub failed_at: String,
    pub retry_after: String,
}
pub(in crate::sandbox) fn deferred_detail(
    envelope: &AgentCommandEnvelope,
    operation: u64,
    turn: u64,
) -> String {
    use sha2::{Digest, Sha256};
    let proof = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&envelope.continuation).expect("typed provenance"))
    );
    serde_json::to_string(&(
        &envelope.command_id,
        &envelope.request_fingerprint,
        proof,
        operation,
        turn,
    ))
    .expect("typed continuation proof")
}
impl AdmittedAgentCommand {
    // formal: open — Compare the parsed retained retry timestamp to the supplied clock. Missing or unreadable timestamps project to None. | cma_operation_runner::fenced_timeout::turn_rules::turn_deferred
    pub fn continuation_retry_delay(&self, now: &str) -> std::time::Duration {
        let retry = self.work.deferred_attempts.last()
            .and_then(|attempt| crate::seconds_from_rfc3339(&attempt.retry_after));
        let action = turn_deferred(DeferredSource::Remaining {
            retry,
            now: crate::seconds_from_rfc3339(now),
        });
        let DeferredAction::Wait(seconds) = action else {
            unreachable!("remaining delay only selects a wait");
        };
        std::time::Duration::from_secs(seconds)
    }

    // formal: open — Preserve refusal order, retained fingerprint and backoff. Conversion of the original failure timestamp and materialization of the retry deadline still sit in this caller. | cma_operation_runner::fenced_timeout::turn_rules::turn_deferred
    pub(super) fn defer_source_attempt(
        &mut self,
        agent: &crate::sandbox::Agent,
        allowed: bool,
        cursor: u64,
        at: &str,
    ) -> Result<(), CommandLedgerError> {
        let now = crate::now_rfc3339();
        let source = DeferredSource::Retry {
            allowed,
            clock: TurnClock {
                now: crate::seconds_from_rfc3339(&now),
                deadline: crate::seconds_from_rfc3339(&self.queue_deadline),
            },
            stopping: agent.requested_stop_reason.is_some(),
            ready: agent.status == crate::sandbox::AgentStatus::Ready,
            active: agent.conversation.active_turn,
            attempts: self.work.deferred_attempts.len(),
            limit: MAX_DEFERRED_ATTEMPTS,
            dispatch: self.work.dispatch.is_some(),
        };
        let delay = match turn_deferred(source) {
            DeferredAction::Requeue(delay) => delay,
            DeferredAction::Corrupt | DeferredAction::Wait(_) => return Err(CommandLedgerError::Corrupt),
            refusal => {
                let code = match refusal {
                    DeferredAction::Revoked => CommandFailureCode::AuthorityRevoked,
                    DeferredAction::Expired => CommandFailureCode::QueueTimeout,
                    DeferredAction::AgentUnavailable => CommandFailureCode::AgentUnavailable,
                    DeferredAction::AuthorityUnavailable => CommandFailureCode::AuthorityUnavailable,
                    _ => return Err(CommandLedgerError::Corrupt),
                };
                self.work.failure = Some(CommandFailure { code, at: now });
                return Ok(());
            }
        };
        let dispatch = self.work.dispatch.take().ok_or(CommandLedgerError::Corrupt)?;
        let failed = crate::seconds_from_rfc3339(at).ok_or(CommandLedgerError::Corrupt)?;
        self.work.deferred_attempts.push(DeferredCommandAttempt {
            dispatch,
            fingerprint: self.receipt.envelope.request_fingerprint.clone(),
            failure_cursor: cursor,
            failed_at: at.into(),
            retry_after: crate::rfc3339_at(
                std::time::UNIX_EPOCH + std::time::Duration::from_secs(failed + delay),
            ),
        });
        self.status = AgentResponseStatus::Queued;
        self.work.lease = None;
        self.work.failure = None;
        self.work.observation = None;
        Ok(())
    }
}
// formal: open — Project each stored attempt and validate the original history, preserving the empty path. | cma_operation_runner::fenced_timeout::turn_rules::turn_attempt_history
pub(super) fn validate_attempts(command: &AdmittedAgentCommand) -> Result<(), CommandLedgerError> {
    let envelope = &command.receipt.envelope;
    let attempts = &command.work.deferred_attempts;
    let rows: Vec<_> = attempts
        .iter()
        .take(MAX_DEFERRED_ATTEMPTS + 1)
        .map(|attempt| {
            let dispatch = &attempt.dispatch;
            RetainedAttempt {
                claim: super::worker::turn_claim(&dispatch.claim),
                generation: dispatch.runtime_generation,
                delivery: super::ledger_delivery(dispatch.delivery),
                operation: dispatch.operation_sequence,
                turn: dispatch.turn_sequence,
                cursor: attempt.failure_cursor,
                fingerprint: &attempt.fingerprint,
                fenced_at: crate::seconds_from_rfc3339(&dispatch.fenced_at),
                failed_at: crate::seconds_from_rfc3339(&attempt.failed_at),
                retry_at: crate::seconds_from_rfc3339(&attempt.retry_after),
            }
        })
        .collect();
    let history = AttemptHistory {
        agent: envelope.agent_id.as_str(),
        command: envelope.command_id.as_str(),
        fingerprint: &envelope.request_fingerprint,
        limit: MAX_DEFERRED_ATTEMPTS,
        continuation: envelope.continuation.is_some(),
        attempts: &rows,
        current_operation: command.work.dispatch.as_ref().map(|dispatch| dispatch.operation_sequence),
    };
    if turn_attempt_history(history) {
        Ok(())
    } else {
        Err(CommandLedgerError::Corrupt)
    }
}

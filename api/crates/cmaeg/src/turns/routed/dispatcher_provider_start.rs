use super::super::journal::valid_response;
use super::super::start_decision::{StartAction, StartEvidence};
use super::*;
use crate::telemetry::external_outcome::{Attempt, AttemptResult};

pub(super) type NonAdmission = Option<(String, Option<std::time::Duration>)>;

impl StartResult {
    // formal: open — Validate the receipt ID and refusal code before projecting start evidence.
    pub(super) fn evidence(self) -> StartEvidence<String, NonAdmission> {
        match self {
            Self::Accepted { response_id } if valid_response(&response_id) => {
                StartEvidence::Accepted(response_id)
            }
            Self::Rejected { code } if !code.is_empty() && code.len() <= 128 => {
                StartEvidence::Rejected(code)
            }
            Self::NotAccepted => StartEvidence::NotAccepted(None),
            Self::NotAcceptedWithCode { code, retry_after } => {
                StartEvidence::NotAccepted(Some((code, retry_after)))
            }
            _ => StartEvidence::Unknown,
        }
    }
}

impl Dispatcher {
    // formal: core — Apply the decision under the journal fence and publish its observation. | start_decision::start_action
    pub(super) async fn finish_provider_start(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        lease: &mut Lease,
        body: FrozenTurn,
        current: Arc<ResolvedChannel>,
        action: StartAction<String, NonAdmission>,
    ) -> Result<RunResult, ExecutionError> {
        match action {
            StartAction::Settle(response_id) => {
                self.journal.guard(lease).await?;
                let mut next = lease.state.clone();
                next.phase = Phase::Accepted {
                    response_id: response_id.clone(),
                    durable_cursor: None,
                };
                next.accepted_at_ms
                    .get_or_insert_with(|| (self.journal.clock_ms)());
                self.journal.commit(lease, next).await?;
                self.journal
                    .observe(
                        &plan.identity,
                        crate::activity::Change::state(
                            target.launch.consumer.as_str(),
                            crate::activity::ConsumerState::Accepted,
                            Some(response_id.clone()),
                        ),
                    )
                    .await;
                Ok(RunResult::Replay {
                    body: Box::new(body),
                    response_id,
                    durable_cursor: None,
                })
            }
            StartAction::Retry(None) => {
                let Some(delay) = self.journal.defer_retry(lease, None, false).await? else {
                    return Ok(RunResult::Done(DispatchOutcome::Terminal(
                        lease.state.phase.clone(),
                    )));
                };
                Ok(RunResult::Done(DispatchOutcome::Retry(delay)))
            }
            StartAction::Retry(Some((code, retry_after))) => {
                self.journal.record_non_admission(lease, &code).await?;
                let Some(delay) = self.journal.defer_retry(lease, retry_after, false).await? else {
                    return Ok(RunResult::Done(DispatchOutcome::Terminal(
                        lease.state.phase.clone(),
                    )));
                };
                let acknowledge = code == "conversation_not_ready"
                    && body.delivery.destination.is_origin()
                    && super::readiness_acknowledgement::allows_acknowledgement(
                        &body.delivery.policy,
                    );
                let mut change = crate::activity::Change::state(
                    target.launch.consumer.as_str(),
                    crate::activity::ConsumerState::Queued,
                    None,
                );
                change.last_non_admission_code = Some(code);
                self.journal.observe(&plan.identity, change).await;
                // The proved non-admission and retry deadline are already durable
                // before a progress delivery can interrupt this invocation.
                if acknowledge {
                    self.acknowledge_readiness_wait(plan, target, lease, current)
                        .await;
                }
                Ok(RunResult::Done(DispatchOutcome::Retry(delay)))
            }
            StartAction::Refuse(code) => {
                let phase = Phase::Refused { code };
                self.journal.transition(lease, phase.clone()).await?;
                self.journal
                    .observe(
                        &plan.identity,
                        crate::activity::Change::state(
                            target.launch.consumer.as_str(),
                            crate::activity::ConsumerState::Refused,
                            None,
                        ),
                    )
                    .await;
                Ok(RunResult::Done(DispatchOutcome::Terminal(phase)))
            }
            action @ (StartAction::RetryUnconfirmed(_) | StartAction::RetainUnconfirmed) => {
                let retry = if let StartAction::RetryUnconfirmed(hint) = action {
                    let retry_after = hint.flatten().and_then(|(_, delay)| delay);
                    self.journal.defer_retry(lease, retry_after, true).await?
                } else {
                    self.journal.transition(lease, Phase::Unknown).await?;
                    None
                };
                self.journal
                    .observe(
                        &plan.identity,
                        crate::activity::Change::state(
                            target.launch.consumer.as_str(),
                            crate::activity::ConsumerState::Unknown,
                            None,
                        ),
                    )
                    .await;
                Ok(RunResult::Done(
                    retry.map_or(DispatchOutcome::Unknown, DispatchOutcome::Retry),
                ))
            }
        }
    }

    pub(super) fn observe_provider_recovery(
        &self,
        scope: &Scope<'_>,
        result: &Result<RunResult, ExecutionError>,
        provider_returned: bool,
    ) {
        let (observation, result) = match result {
            Ok(RunResult::Replay { .. }) => (Observation::Accepted, AttemptResult::Recovered),
            Ok(RunResult::Done(DispatchOutcome::Retry(_))) => (
                Observation::ProviderRetryRequired,
                AttemptResult::RetryRequired,
            ),
            Ok(RunResult::Done(DispatchOutcome::Terminal(Phase::Refused { .. }))) => {
                (Observation::Rejected, AttemptResult::Rejected)
            }
            Ok(RunResult::Done(DispatchOutcome::Unknown)) => {
                (Observation::ProviderUncertain, AttemptResult::StillUnknown)
            }
            Err(ExecutionError::Unavailable | ExecutionError::Uncertain) if provider_returned => {
                (Observation::WriteUnconfirmed, AttemptResult::Unavailable)
            }
            Err(ExecutionError::Unavailable | ExecutionError::Uncertain) => (
                Observation::RecoveryStorageUnavailable,
                AttemptResult::Unavailable,
            ),
            Err(ExecutionError::LostLease | ExecutionError::AuthorityChanged) => {
                (Observation::RecoveryAuthorityLost, AttemptResult::Refused)
            }
            _ => (Observation::RecoveryRefused, AttemptResult::Refused),
        };
        self.journal.observe_external(
            scope,
            observation,
            Some(Attempt::RetryOriginalRequest(result)),
        );
    }
}

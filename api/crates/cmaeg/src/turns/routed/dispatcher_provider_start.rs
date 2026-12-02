use super::*;
use crate::telemetry::external_outcome::{Attempt, AttemptResult};

impl Dispatcher {
    pub(super) async fn finish_provider_start(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        lease: &mut Lease,
        body: FrozenTurn,
        current: Arc<ResolvedChannel>,
        started: StartResult,
    ) -> Result<RunResult, ExecutionError> {
        match started {
            StartResult::Accepted { response_id } if valid_response(&response_id) => {
                self.journal
                    .transition(
                        lease,
                        Phase::Accepted {
                            response_id: response_id.clone(),
                            durable_cursor: None,
                        },
                    )
                    .await?;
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
            StartResult::NotAccepted => {
                self.journal.transition(lease, Phase::Prepared).await?;
                Ok(RunResult::Done(DispatchOutcome::Retry))
            }
            StartResult::NotAcceptedWithCode { code } => {
                self.journal.record_non_admission(lease, &code).await?;
                let acknowledge = code == "conversation_not_ready"
                    && body.delivery.destination.is_origin()
                    && super::readiness_acknowledgement::allows_acknowledgement(
                        &body.delivery.policy,
                    );
                let recoverable_ack = self.preparation_acknowledgement_enabled();
                if acknowledge && !recoverable_ack {
                    self.acknowledge_readiness_wait(plan, target, lease, current.clone())
                        .await;
                }
                let mut change = crate::activity::Change::state(
                    target.launch.consumer.as_str(),
                    crate::activity::ConsumerState::Queued,
                    None,
                );
                change.last_non_admission_code = Some(code);
                self.journal.observe(&plan.identity, change).await;
                self.journal.transition(lease, Phase::Prepared).await?;
                // Publish the proved no-admission retry before a delivery
                // interruption can leave the provider start in doubt.
                if acknowledge && recoverable_ack {
                    self.acknowledge_readiness_wait(plan, target, lease, current)
                        .await;
                }
                Ok(RunResult::Done(DispatchOutcome::Retry))
            }
            StartResult::Rejected { code } if !code.is_empty() && code.len() <= 128 => {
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
            _ => {
                self.journal.transition(lease, Phase::Unknown).await?;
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
                Ok(RunResult::Done(DispatchOutcome::Unknown))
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
            Ok(RunResult::Done(DispatchOutcome::Retry)) => (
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

pub use super::dispatcher_authority::Authority;
pub(super) use super::dispatcher_authority::{current_target, validate_current};
use super::{
    model::*,
    retained_recovery::RetainedRecovery,
    start_decision::{start_action, StartAction},
    BindingPreparation, Journal,
};
use crate::telemetry::routed_turn;
use crate::{
    channels::resolver::ResolvedChannel,
    ingress::routing_store::{
        AdmissionError, AdmittedPlan, EventIdentity, PlanStore, StoredTarget,
    },
    telemetry::external_outcome::{Observation, Scope, Stage},
};
use std::{sync::Arc, time::Duration};

pub use super::execution_port::{
    ContinuationPreparation, ExecutionPort, PrepareOutcome, StartResult,
};

#[path = "execution_deadline.rs"]
mod deadline;
#[path = "dispatcher_preparation.rs"]
mod preparation;
#[path = "dispatcher_start.rs"]
mod start;
use start::PreparedInput;
#[path = "dispatcher_provider_start.rs"]
mod provider_start;
#[path = "readiness_acknowledgement.rs"]
mod readiness_acknowledgement;
#[cfg(test)]
pub(super) use preparation::preparation_failure_code;

pub enum DispatchOutcome {
    /// Ownership and exact body needed by a separately durable delivery worker.
    /// Known accepted responses are never submitted again.
    Replay {
        lease: Box<Lease>,
        body: Box<FrozenTurn>,
        plan: super::ReplayPlan,
        response_id: String,
        durable_cursor: Option<u64>,
    },
    Unknown,
    Retry(Duration),
    TimedOut,
    Terminal(Phase),
}

pub struct Dispatcher {
    plans: PlanStore,
    journal: Journal,
    authority: Arc<dyn Authority>,
    port: Arc<dyn ExecutionPort>,
    acknowledgement: Option<readiness_acknowledgement::Acknowledgement>,
}
impl Dispatcher {
    pub fn new(
        plans: PlanStore,
        mut journal: Journal,
        authority: Arc<dyn Authority>,
        port: Arc<dyn ExecutionPort>,
    ) -> Self {
        journal.start_measurement = plans.start_measurement.clone();
        if let Some(fence) = &plans.start_fence {
            journal.start_fence = fence.clone();
        }
        Self {
            plans,
            journal,
            authority,
            port,
            acknowledgement: None,
        }
    }
    pub fn journal(&self) -> &Journal {
        &self.journal
    }

    /// Only an ID belonging to the committed original plan can be dispatched.
    /// This never reroutes a retry against today's routing policy.
    pub async fn dispatch(
        &self,
        identity: &EventIdentity,
        target_id: &str,
        worker: &str,
    ) -> Result<DispatchOutcome, ExecutionError> {
        self.dispatch_with_recovery(identity, target_id, worker, None, None)
            .await
    }

    pub(super) async fn dispatch_with_recovery(
        &self,
        identity: &EventIdentity,
        target_id: &str,
        worker: &str,
        recovery: Option<&RetainedRecovery>,
        admitted: Option<&Arc<AdmittedPlan>>,
    ) -> Result<DispatchOutcome, ExecutionError> {
        let reserved_ticket = self.journal.start_fence.take(identity, target_id);
        let plan = match admitted {
            Some(plan) if &plan.identity == identity => plan.clone(),
            Some(_) => return Err(ExecutionError::Invalid),
            None => Arc::new(
                self.plans
                    .load(identity)
                    .await
                    .map_err(admission_error)?
                    .ok_or(ExecutionError::Invalid)?,
            ),
        };
        let target_index = plan
            .targets
            .iter()
            .position(|target| target.id == target_id)
            .ok_or(ExecutionError::Invalid)?;
        let target = &plan.targets[target_index];
        let mut ticket =
            reserved_ticket.unwrap_or_else(|| self.journal.start_fence.enter(&plan, target));
        if let Some(recovery) = recovery {
            if let Some(outcome) = self.retained_outcome(&plan, target, recovery).await? {
                return Ok(outcome);
            }
        }
        let mut lease = self.journal.claim(&plan, target, worker).await?;
        if lease.state.phase.terminal() || matches!(lease.state.phase, Phase::Accepted { .. }) {
            ticket.release();
        }
        let result = self
            .run_before_deadline(&plan, target, &mut lease, &mut ticket)
            .await;
        ticket.release();
        let result = match result {
            Err(ExecutionError::Expired) => match self.journal.expire_pending(&mut lease).await {
                Ok(Some(phase)) => Ok(RunResult::Done(DispatchOutcome::Terminal(phase))),
                Ok(None) => Err(ExecutionError::Expired),
                Err(error) => Err(error),
            },
            result => result,
        };
        match result {
            Ok(RunResult::Replay {
                body,
                response_id,
                durable_cursor,
            }) => {
                let plan = super::ReplayPlan::captured(plan, target_index, &lease);
                Ok(DispatchOutcome::Replay {
                    lease: Box::new(lease),
                    body,
                    plan,
                    response_id,
                    durable_cursor,
                })
            }
            Ok(RunResult::Done(outcome)) => {
                if let DispatchOutcome::Terminal(Phase::Refused { code }) = &outcome {
                    self.observe_refusal(&plan, target, code).await;
                    self.deliver_terminal_notice(&plan, target, &mut lease, code)
                        .await?;
                }
                self.journal.release(&mut lease).await?;
                Ok(outcome)
            }
            Err(error) => {
                if error == ExecutionError::AuthorityChanged {
                    routed_turn::refused();
                }
                if let Some(measurement) = &self.plans.start_measurement {
                    measurement.unknown(&plan.admission_id, "dispatch_refused_or_failed");
                }
                let _ = self.journal.release(&mut lease).await;
                Err(error)
            }
        }
    }
    pub(super) async fn observe_refusal(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        code: &str,
    ) {
        self.journal
            .observe(
                &plan.identity,
                crate::activity::Change::refused(target.launch.consumer.as_str(), code),
            )
            .await;
    }

    pub(super) async fn current(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
    ) -> Result<Arc<ResolvedChannel>, ExecutionError> {
        let current = current_target(self.authority.as_ref(), plan, target).await?;
        if !plan.current_preparation_source(&current.definition, &self.journal.keys) {
            return Err(ExecutionError::AuthorityChanged);
        }
        Ok(current)
    }
    async fn run(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        lease: &mut Lease,
        active_scope: &mut Option<Arc<super::live_scope::Scope>>,
        ticket: &mut cmaeg_execution::turns::sequencer::Ticket,
    ) -> Result<RunResult, ExecutionError> {
        if lease.state.phase.terminal() {
            if matches!(lease.state.phase, Phase::Completed { .. }) {
                self.journal
                    .project_execution(&plan.identity, target.launch.consumer.as_str(), lease)
                    .await?;
            }
            return Ok(RunResult::Done(DispatchOutcome::Terminal(
                lease.state.phase.clone(),
            )));
        }
        let support = self.port.support(&target.launch.provider);
        let outcome_scope = Scope {
            stage: Stage::ProviderStart,
            operation: &target.id,
            target: &target.id,
            admitted_at: plan.admitted_at,
        };
        if let Phase::Accepted {
            response_id,
            durable_cursor,
        } = &lease.state.phase
        {
            // Retained read/replay may outlive the original event, but platform
            // delivery must still enforce its unchanged reference expiry.
            self.current(plan, target).await?;
            routed_turn::activate(
                target.launch.provider.slug.as_str(),
                self.plans.ingress_timing(plan),
            );
            if !support.response_replay {
                return Err(ExecutionError::Unsupported);
            }
            let body = self.journal.body(lease).await?;
            self.journal
                .observe_external(&outcome_scope, Observation::Accepted, None);
            return Ok(RunResult::Replay {
                response_id: response_id.clone(),
                durable_cursor: *durable_cursor,
                body: Box::new(body),
            });
        }
        if lease.state.event_expires_at <= (self.journal.clock)() {
            return Err(ExecutionError::Expired);
        }
        if self.journal.refuse_exhausted_retry(lease).await? {
            return Ok(RunResult::Done(DispatchOutcome::Terminal(
                lease.state.phase.clone(),
            )));
        }
        if let Some(delay) = self.journal.retry_delay(lease) {
            return Ok(RunResult::Done(DispatchOutcome::Retry(delay)));
        }
        if !support.response_replay {
            return Err(ExecutionError::Unsupported);
        }
        let current = self.current(plan, target).await?;
        let recovering = matches!(lease.state.phase, Phase::Starting | Phase::Unknown);
        if recovering && !support.exact_body_idempotency {
            self.journal.transition(lease, Phase::Unknown).await?;
            self.journal
                .observe_external(&outcome_scope, Observation::NoIdempotency, None);
            return Ok(RunResult::Done(DispatchOutcome::Unknown));
        }
        routed_turn::activate(
            target.launch.provider.slug.as_str(),
            self.plans.ingress_timing(plan),
        );
        if ticket.waits() {
            routed_turn::mark_fenced();
        }
        // Pending has no prepared body or durable start marker. A Prepared
        // target may already have posted from another owner and been refused.
        let first_attempt = lease.state.phase == Phase::Pending;
        let acknowledgement_at = matches!(lease.state.phase, Phase::Pending | Phase::Prepared)
            .then(|| self.preparation_acknowledgement_at(plan, target, &current))
            .flatten();
        let prepared = match self
            .prepare_fenced(
                plan,
                target,
                lease,
                current.clone(),
                acknowledgement_at,
                ticket,
            )
            .await
        {
            Ok(PrepareOutcome::Ready(body)) => body,
            Ok(PrepareOutcome::Refused { code }) => {
                let phase = Phase::Refused { code };
                self.journal.transition(lease, phase.clone()).await?;
                return Ok(RunResult::Done(DispatchOutcome::Terminal(phase)));
            }
            Err(error) => {
                self.observe_preparation_failure(plan, target, &error).await;
                return Err(error);
            }
        };
        let prepared = match prepared {
            Some(prepared) => prepared,
            None => PreparedInput::Frozen(Box::new(self.journal.body(lease).await?)),
        };
        let body = self
            .start_prepared(plan, target, lease, prepared, &current, acknowledgement_at)
            .await?;
        // The confirmed start marker precedes the final live authority checks and POST.
        let current = self.current(plan, target).await?;
        if lease.state.event_expires_at <= (self.journal.clock)() {
            return Err(ExecutionError::Expired);
        }
        let credential = current
            .definition
            .consumer(Some(&target.launch.consumer))
            .and_then(|consumer| consumer.credential)
            .ok_or(ExecutionError::AuthorityChanged)?;
        let mut change = crate::activity::Change::state(
            target.launch.consumer.as_str(),
            crate::activity::ConsumerState::Dispatching,
            None,
        );
        change.provider = Some(target.launch.provider.slug.to_string());
        change.conversation_id = Some(target.launch.event.conversation_id.to_string());
        change.display_name = current
            .definition
            .consumer(Some(&target.launch.consumer))
            .map(|c| c.label.to_owned());
        self.journal.observe(&plan.identity, change).await;
        self.journal.guard(lease).await?;
        let scope = super::live_scope::Scope::new(
            self.journal.clone(),
            super::live_scope::Capture::execution(lease.clone(), None),
        );
        let attempt = self
            .plans
            .start_measurement
            .as_ref()
            .map(|m| m.attempt(&plan.admission_id, first_attempt));
        let timing = self
            .plans
            .ingress_timing(plan)
            .map(|timing| timing.with_attempt(attempt.clone()))
            .or_else(|| {
                attempt.clone().map(|a| {
                    crate::telemetry::timing::IngressTiming::with_provider_start("routed", Some(a))
                })
            });
        if let Some(timing) = &timing {
            routed_turn::apply_media(timing);
        }
        let mut submitted = false;
        let on_submit = (recovering && self.journal.external_outcomes.is_some()).then(|| {
            Box::new(|| {
                submitted = true;
                self.journal
                    .observe_external(&outcome_scope, Observation::ReplayingRequest, None);
            }) as Box<dyn FnOnce() + Send>
        });
        *active_scope = Some(scope.clone());
        let started = scope
            .run(
                "provider_acceptance",
                self.port.start_observed(
                    &body,
                    &target.launch.provider,
                    credential,
                    timing,
                    on_submit,
                ),
            )
            .await;
        *lease = scope.execution();
        *active_scope = None;
        ticket.release();
        let started = started.map(|started| {
            start_action(
                started.evidence(),
                support.exact_body_idempotency,
                recovering,
            )
        });
        let provider_returned = started.is_ok();
        let accepted = matches!(&started, Ok(StartAction::Settle(_)));
        let unconfirmed = matches!(
            &started,
            Ok(StartAction::RetryUnconfirmed(None) | StartAction::RetainUnconfirmed)
        );
        if let (true, Some(attempt)) = (accepted, &attempt) {
            attempt.accepted();
        }
        let result = match started {
            Ok(action) => {
                self.finish_provider_start(plan, target, lease, body, current, action)
                    .await
            }
            Err(error) => Err(error),
        };
        if recovering {
            if submitted {
                self.observe_provider_recovery(&outcome_scope, &result, provider_returned);
            }
        } else if accepted
            && matches!(
                result,
                Err(ExecutionError::Unavailable | ExecutionError::Uncertain)
            )
        {
            self.journal
                .observe_external(&outcome_scope, Observation::WriteUnconfirmed, None);
        } else if unconfirmed
            && matches!(
                result,
                Ok(RunResult::Done(
                    DispatchOutcome::Unknown | DispatchOutcome::Retry(_)
                ))
            )
        {
            let observation = if support.exact_body_idempotency {
                Observation::ProviderUncertain
            } else {
                Observation::NoIdempotency
            };
            self.journal
                .observe_external(&outcome_scope, observation, None);
        }
        result
    }
}
enum RunResult {
    Replay {
        body: Box<FrozenTurn>,
        response_id: String,
        durable_cursor: Option<u64>,
    },
    Done(DispatchOutcome),
}
pub(super) fn admission_error(error: AdmissionError) -> ExecutionError {
    match error {
        AdmissionError::Expired => ExecutionError::Expired,
        AdmissionError::Unavailable => ExecutionError::Unavailable,
        AdmissionError::Uncertain => ExecutionError::Uncertain,
        _ => ExecutionError::Corrupt,
    }
}

#[cfg(test)]
#[path = "admitted_dispatch_tests.rs"]
mod admitted_tests;

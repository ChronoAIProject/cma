//! Finite, recoverable funding. Lifecycle callers only see provider-neutral ports.
use crate::{config::SandboxBillingConfig, store::MongoSandboxStore};
use async_trait::async_trait;
use cma_operation_runner::fenced_timeout::provision_coverage_quote_rules::{
    provision_coverage_clock, ClockAction, ClockInput,
};
use cma_operation_runner::fenced_timeout::provision_live_funding_rules::{
    provision_funding_jitter, provision_live_coverage, provision_live_funding,
    provision_live_funding_failure, LiveCoverageAction, LiveCoverageObservation, LiveFundingAction,
    LiveFundingEntry, LiveFundingFailure, LiveFundingFailureAction, LiveFundingObservation,
};
use layer2_core::{
    sandbox::Sandbox,
    sandbox_usage::{Allocation, UsageEvent},
    SandboxId,
};
use serde::{Deserialize, Serialize};
use std::{
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

mod admission;
mod evidence;
mod model;
mod mongo;
mod nyxid;
mod runtime_scope;
pub(crate) use runtime_scope::{FundedRuntime, FundingRuntime};
mod recovery;
#[cfg(test)]
mod tests;
pub(crate) use model::*;
use nyxid::NyxIdFundingProvider;
#[cfg(test)]
pub(crate) use tests::pilot::excluded_funding;

const WINDOW_SECONDS: u64 = 300;
const MAX_PROVIDER_RESPONSE_BYTES: usize = 512 * 1024;

#[async_trait]
pub(crate) trait FundingProvider: Send + Sync {
    async fn quote(&self, request: QuoteRequest) -> Result<FundingQuote, FundingError>;
    async fn reserve(&self, request: ReserveRequest) -> Result<FundingWindow, FundingError>;
    async fn recover(&self, request_id: &str) -> Result<Option<FundingWindow>, FundingError>;
    async fn settle(&self, request: EvidenceRequest) -> Result<(), FundingError>;
}

#[async_trait]
pub(crate) trait FundingStateStore: Send + Sync {
    async fn load(&self, id: &SandboxId) -> Result<Option<SandboxBillingState>, FundingError>;
    async fn save(&self, state: &mut SandboxBillingState) -> Result<(), FundingError>;
    async fn events(&self, id: &SandboxId, after: u64) -> Result<Vec<UsageEvent>, FundingError>;
    async fn checkpoint(&self, id: &SandboxId, now: SystemTime) -> Result<(), FundingError>;
    async fn due(&self, now: u64) -> Result<Vec<SandboxBillingState>, FundingError>;
    async fn sandbox(&self, id: &SandboxId) -> Result<Option<Sandbox>, FundingError>;
}

#[async_trait]
pub(crate) trait FundingControl: Send + Sync {
    /// Confirms an exact incarnation's native stop deadline, retaining its home.
    async fn deadline(&self, runtime: FundedRuntime<'_>) -> Result<(), FundingError>;
    async fn pause(
        &self,
        runtime: FundingRuntime<'_>,
        detail: &str,
        now: SystemTime,
    ) -> Result<(), FundingError>;
}

#[async_trait]
pub(crate) trait SandboxFundingAdapter: Send + Sync {
    /// Returns the confirmed exclusive cutoff for the provider creation/resume.
    async fn ensure_coverage(
        &self,
        sandbox: &Sandbox,
        now: SystemTime,
    ) -> Result<Option<u64>, FundingError>;
    /// Marks compute stopped; evidence is delivered asynchronously after ledger commit.
    async fn settle(&self, sandbox: &Sandbox, now: SystemTime) -> Result<(), FundingError>;
    async fn renew_due(&self, now: SystemTime) -> Result<usize, FundingError>;
}

#[derive(Default)]
pub(crate) struct NoopFundingAdapter;
#[async_trait]
impl SandboxFundingAdapter for NoopFundingAdapter {
    async fn ensure_coverage(
        &self,
        _: &Sandbox,
        _: SystemTime,
    ) -> Result<Option<u64>, FundingError> {
        Ok(None)
    }
    async fn settle(&self, _: &Sandbox, _: SystemTime) -> Result<(), FundingError> {
        Ok(())
    }
    async fn renew_due(&self, _: SystemTime) -> Result<usize, FundingError> {
        Ok(0)
    }
}

pub(crate) struct ProviderFundingAdapter {
    provider: Arc<dyn FundingProvider>,
    state: Arc<dyn FundingStateStore>,
    control: Arc<dyn FundingControl>,
}
impl ProviderFundingAdapter {
    fn new(
        provider: Arc<dyn FundingProvider>,
        state: Arc<dyn FundingStateStore>,
        control: Arc<dyn FundingControl>,
    ) -> Arc<Self> {
        Arc::new(Self {
            provider,
            state,
            control,
        })
    }

    // formal: blocked — Persist the selected live funding failure and pause the qualified runtime. | Billing Store, error text and runtime control | provision_live_funding_failure keeps conflicts out of the retry writer and carries original attempts, delay and error. provision_funding_jitter computes the offset from the persisted operation bytes. | sandbox::funding::tests::no_receipt_no_deadline_and_retry_after_is_durable, sandbox::funding::tests::live_funding_conflict_does_not_write_retry_or_pause
    async fn failure(
        &self,
        sandbox: &Sandbox,
        state: &mut SandboxBillingState,
        error: &FundingError,
        now: SystemTime,
    ) -> Result<(), FundingError> {
        // Bound retries and stagger replicas using a persisted random operation identity.
        let failure = match error {
            FundingError::Conflict => LiveFundingFailure::Conflict,
            FundingError::RateLimited(delay) => LiveFundingFailure::RateLimited(error, *delay),
            _ => LiveFundingFailure::Other(error),
        };
        let jitter = if matches!(failure, LiveFundingFailure::Other(_)) {
            provision_funding_jitter(state.operation_id.as_bytes())
        } else {
            0
        };
        let LiveFundingFailureAction::Save {
            error,
            attempts,
            retry_at,
        } = provision_live_funding_failure(failure, state.attempts, jitter, seconds(now))
        else {
            return Ok(());
        };
        state.attempts = attempts;
        state.retry_at = retry_at;
        state.last_error = Some(error.to_string());
        self.state.save(state).await?;
        if let Some(runtime) = FundingRuntime::for_state(state, sandbox)? {
            self.control.pause(runtime, &error.to_string(), now).await?;
        }
        Ok(())
    }

    async fn reconcile(
        &self,
        mut state: SandboxBillingState,
        now: SystemTime,
    ) -> Result<(), FundingError> {
        // Excluded generations are admitted only by lifecycle callers, never a sweep.
        if state.unbilled_generation.is_some() {
            return Ok(());
        }
        let id = SandboxId(state.sandbox_id.clone());
        let Some(sandbox) = self.state.sandbox(&id).await? else {
            return self.reconcile_missing(state, now).await;
        };
        runtime_scope::require_identity(&state, &sandbox)?;
        if state.pending.is_some() {
            if let Err(error) = self.recover_pending(&mut state).await {
                self.failure(&sandbox, &mut state, &error, now).await?;
                return Err(error);
            }
        }
        if !state.windows.is_empty() {
            self.state.checkpoint(&id, now).await?;
        }
        // Evidence outages must not discard a confirmed funding receipt.
        if let Err(error) = self.emit_evidence(&mut state, seconds(now)).await {
            if matches!(error, FundingError::Conflict) {
                return Err(error);
            }
            state.last_error = Some(error.to_string());
            self.state.save(&mut state).await?;
        }
        let observed = Allocation::from_sandbox(&sandbox);
        state.retained_disk_gib = observed.disk_gib;
        let replacement_pending = generation(&sandbox) != state.runtime_generation
            || matches!(
                sandbox.status,
                layer2_core::sandbox::SandboxStatus::Reviving
                    | layer2_core::sandbox::SandboxStatus::Rotating
            );
        // Initial provisioning is admitted by its worker, never resurrected by this sweep.
        let allocation = if state.stopped || !observed.running {
            Allocation {
                running: false,
                cpu_millis: 0,
                memory_mib: 0,
                disk_gib: observed.disk_gib,
            }
        } else {
            observed
        };
        let result = if !replacement_pending && (allocation.running || allocation.disk_gib > 0) {
            self.fund(&sandbox, &mut state, allocation, seconds(now))
                .await
        } else {
            Ok(())
        };
        if let Err(error) = result {
            self.failure(&sandbox, &mut state, &error, now).await?;
            return Err(error);
        }
        if !replacement_pending && sandbox.runtime.is_some() && !state.stopped {
            if let Some(receipt) = &state.current {
                if receipt.covered_until > seconds(now) {
                    let runtime = FundingRuntime::for_state(&state, &sandbox)?
                        .ok_or(FundingError::Conflict)?
                        .confirmed(receipt)?;
                    if let Err(error) = self.control.deadline(runtime).await {
                        self.failure(&sandbox, &mut state, &error, now).await?;
                        return Err(error);
                    }
                }
            }
        }
        state.retry_at = seconds(now).saturating_add(5);
        self.state.save(&mut state).await
    }
}

#[async_trait]
impl SandboxFundingAdapter for ProviderFundingAdapter {
    // formal: blocked — Obtain live coverage before releasing the configured funding cutoff. | Billing Store, original model, runtime control and elapsed clock | provision_live_funding qualifies the exact billing load and entry. provision_live_coverage and provision_coverage_clock order the real fund result and elapsed sample before authorizing runtime. | sandbox::funding::tests::reserve_is_durable_idempotent_and_renews_only_at_boundary, sandbox::funding::tests::successful_fund_with_future_coverage_never_sets_the_runtime_deadline
    async fn ensure_coverage(
        &self,
        sandbox: &Sandbox,
        now: SystemTime,
    ) -> Result<Option<u64>, FundingError> {
        let started = std::time::Instant::now();
        let generation = generation(sandbox);
        use LiveFundingAction as Action;
        use LiveFundingObservation as Observation;
        let mut state = match provision_live_funding::<_, (), _>(Observation::Load(
            self.state.load(&sandbox.id).await,
        )) {
            Action::UseState(state) => state,
            Action::CreateState => {
                let mut state = SandboxBillingState::new(sandbox, generation);
                self.state.save(&mut state).await?;
                state
            }
            Action::Refuse(error) => return Err(error),
            _ => unreachable!("billing load can only find, create or refuse state"),
        };
        let observed = Observation::Entry(LiveFundingEntry {
            owner: (&state.owner_id, sandbox.owner.as_str()),
            sandbox: (&state.sandbox_id, sandbox.id.as_str()),
            generation,
            current_generation: state.runtime_generation,
            unbilled_generation: state.unbilled_generation,
            stopped: state.stopped,
            retry_at: state.retry_at,
            has_last_error: state.last_error.is_some(),
            now: seconds(now),
        });
        match provision_live_funding::<(), (), ()>(observed) {
            Action::Fund => {}
            Action::ReturnUnbilled => return Ok(None),
            Action::RefuseIdentity => {
                return Err(FundingError::Invalid("funding owner changed".into()))
            }
            Action::RefuseStopped => {
                return Err(FundingError::Unfunded(
                    "stopped compute requires a new runtime generation".into(),
                ))
            }
            Action::RetryScheduled => {
                return Err(FundingError::Retryable("funding retry is scheduled".into()))
            }
            _ => unreachable!("billing entry can only fund, refuse or finish unbilled"),
        }
        use LiveCoverageAction as Coverage;
        use LiveCoverageObservation as CoverageObservation;
        let funded = self
            .fund(
                sandbox,
                &mut state,
                maximum_allocation(sandbox),
                seconds(now),
            )
            .await;
        match provision_live_coverage::<(), (), _>(CoverageObservation::Funded(funded)) {
            Coverage::ReadWindow => {}
            Coverage::RecordFailure(error) => {
                self.failure(sandbox, &mut state, &error, now).await?;
                return Err(error);
            }
            _ => unreachable!("the fund result can only record failure or read its window"),
        }
        let mut observed = CoverageObservation::AfterFund {
            unbilled_generation: state.unbilled_generation,
            requested_generation: generation,
            current: state.current.as_ref(),
        };
        loop {
            observed = match provision_live_coverage(observed) {
                Coverage::ReturnUnbilled => return Ok(None),
                Coverage::MissingWindow => {
                    return Err(FundingError::Invalid("funding receipt missing".into()));
                }
                Coverage::SampleClock(receipt) => {
                    let observed_now = seconds(now).saturating_add(started.elapsed().as_secs());
                    match provision_coverage_clock(ClockInput::Sampled {
                        coverage_start: state.coverage_start,
                        covered_until: receipt.covered_until,
                        observed_now,
                    }) {
                        ClockAction::Live { until } => CoverageObservation::Live {
                            until,
                            bound: sandbox.runtime.is_some(),
                            window: receipt,
                        },
                        ClockAction::NotLive(detail) => {
                            return Err(FundingError::Retryable(detail.into()))
                        }
                        _ => unreachable!("a sampled receipt can only cover or refuse"),
                    }
                }
                Coverage::QualifyRuntime(until, receipt) => {
                    let runtime = FundingRuntime::for_state(&state, sandbox).and_then(|runtime| {
                        runtime
                            .map(|runtime| runtime.confirmed(receipt))
                            .transpose()
                    });
                    CoverageObservation::Runtime(until, runtime)
                }
                Coverage::SetDeadline(until, runtime) => {
                    CoverageObservation::Deadline(until, self.control.deadline(runtime).await)
                }
                Coverage::Conflict => return Err(FundingError::Conflict),
                Coverage::Refuse(error) => return Err(error),
                Coverage::ReturnCutoff(until) => return Ok(Some(until)),
                Coverage::ReadWindow | Coverage::RecordFailure(_) => {
                    unreachable!("window qualification follows the successful fund")
                }
            };
        }
    }

    async fn settle(&self, sandbox: &Sandbox, now: SystemTime) -> Result<(), FundingError> {
        if let Some(mut state) = self.state.load(&sandbox.id).await? {
            if !runtime_scope::completion_applies(&state, sandbox)? {
                return Ok(());
            }
            if state.unbilled_generation.is_some() {
                return Ok(());
            }
            state.stopped = true;
            state.retry_at = seconds(now);
            self.state.save(&mut state).await?;
        }
        Ok(())
    }

    async fn renew_due(&self, now: SystemTime) -> Result<usize, FundingError> {
        use futures_util::{stream, StreamExt};
        let states = self.state.due(seconds(now)).await?;
        let mut results = stream::iter(states.into_iter().map(|state| self.reconcile(state, now)))
            .buffer_unordered(16);
        let mut completed = 0;
        while let Some(result) = results.next().await {
            match result {
                Ok(()) => completed += 1,
                Err(error) => tracing::warn!(%error, "Sandbox funding reconciliation will retry"),
            }
        }
        Ok(completed)
    }
}

pub(crate) fn production(
    config: Option<SandboxBillingConfig>,
    store: Arc<MongoSandboxStore>,
    adapter: Arc<dyn layer3_adapter::SandboxAdapter>,
    deployment: String,
) -> Result<Arc<dyn SandboxFundingAdapter>, String> {
    let Some(config) = config else {
        return Ok(Arc::new(NoopFundingAdapter));
    };
    tracing::info!(producer_id = %config.producer_id, "NyxID Sandbox funding enabled");
    Ok(ProviderFundingAdapter::new(
        NyxIdFundingProvider::new(config)?,
        Arc::new(mongo::MongoFundingStateStore(store.clone())),
        Arc::new(mongo::RuntimeControl {
            store,
            adapter,
            deployment,
        }),
    ))
}

pub(crate) struct FundingRenewalWorker {
    adapter: Arc<dyn SandboxFundingAdapter>,
}
impl FundingRenewalWorker {
    pub(crate) fn new(adapter: Arc<dyn SandboxFundingAdapter>) -> Self {
        Self { adapter }
    }
    pub(crate) fn spawn(
        self,
        mut stop: tokio::sync::watch::Receiver<bool>,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(5));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = stop.changed() => break,
                    _ = tick.tick() => {
                        tokio::select! {
                            _ = stop.changed() => break,
                            result = self.adapter.renew_due(SystemTime::now()) => {
                                if let Err(error) = result { tracing::warn!(%error, "Sandbox funding sweep failed"); }
                            }
                        }
                    }
                }
            }
        })
    }
}

//! Finite, recoverable funding. Lifecycle callers only see provider-neutral ports.
use crate::funding_rules;
use async_trait::async_trait;
use layer2_core::{
    SandboxId,
    sandbox::Sandbox,
    sandbox_usage::{Allocation, UsageEvent},
};
use serde::{Deserialize, Serialize};
use std::{
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

mod admission;
mod evidence;
mod model;
pub mod producer_wire;
mod runtime_scope;
pub use runtime_scope::{FundedRuntime, FundingRuntime};
mod recovery;
#[cfg(test)]
mod tests;
pub use model::*;

const WINDOW_SECONDS: u64 = 300;

#[async_trait]
pub trait FundingProvider: Send + Sync {
    async fn quote(&self, request: QuoteRequest) -> Result<FundingQuote, FundingError>;
    async fn reserve(&self, request: ReserveRequest) -> Result<FundingWindow, FundingError>;
    async fn recover(&self, request_id: &str) -> Result<Option<FundingWindow>, FundingError>;
    async fn settle(&self, request: EvidenceRequest) -> Result<(), FundingError>;
}

#[async_trait]
pub trait FundingStateStore: Send + Sync {
    async fn load(&self, id: &SandboxId) -> Result<Option<SandboxBillingState>, FundingError>;
    async fn save(&self, state: &mut SandboxBillingState) -> Result<(), FundingError>;
    async fn events(&self, id: &SandboxId, after: u64) -> Result<Vec<UsageEvent>, FundingError>;
    async fn checkpoint(&self, id: &SandboxId, now: SystemTime) -> Result<(), FundingError>;
    async fn due(&self, now: u64) -> Result<Vec<SandboxBillingState>, FundingError>;
    async fn sandbox(&self, id: &SandboxId) -> Result<Option<Sandbox>, FundingError>;
}

#[async_trait]
pub trait FundingControl: Send + Sync {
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
pub trait SandboxFundingAdapter: Send + Sync {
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
pub struct NoopFundingAdapter;
#[async_trait]
impl SandboxFundingAdapter for NoopFundingAdapter {
    // formal: blocked — Async trait future projection returns the fixed unbilled result | funding_ports::disabled_adapter_makes_no_external_calls
    async fn ensure_coverage(
        &self,
        _: &Sandbox,
        _: SystemTime,
    ) -> Result<Option<u64>, FundingError> {
        Ok(None)
    }
    // formal: blocked — Async trait future projection returns success without an effect | funding_ports::disabled_adapter_makes_no_external_calls
    async fn settle(&self, _: &Sandbox, _: SystemTime) -> Result<(), FundingError> {
        Ok(())
    }
    // formal: blocked — Async trait future projection returns zero reconciled rows | funding_ports::disabled_adapter_makes_no_external_calls
    async fn renew_due(&self, _: SystemTime) -> Result<usize, FundingError> {
        Ok(0)
    }
}

pub struct ProviderFundingAdapter {
    provider: Arc<dyn FundingProvider>,
    state: Arc<dyn FundingStateStore>,
    control: Arc<dyn FundingControl>,
}
impl ProviderFundingAdapter {
    // formal: blocked — Arc allocation retains the supplied funding ports | funding_ports::reserve_is_durable_idempotent_and_renews_only_at_boundary
    pub fn new(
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

    // formal: blocked — Use funding_provider_failure_retry on the original error and operation before the fenced save and pause | funding_ports::old_reservation_recovery_failure_cannot_pause_a_replacement_runtime
    async fn failure(
        &self,
        sandbox: &Sandbox,
        state: &mut SandboxBillingState,
        error: &FundingError,
        now: SystemTime,
    ) -> Result<(), FundingError> {
        let Some((attempts, retry_at)) = funding_rules::funding_provider_failure_retry(
            error,
            state.operation_id.as_bytes(),
            state.attempts,
            seconds(now),
        ) else {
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

    /// Reconcile a snapshot selected by the funding state store under its save fence.
    // formal: blocked — Await recovery, checkpoint, evidence and renewal using funding_sweep_due, funding_checkpoint_required, funding_continue_evidence, sweep_allocation and funding_sweep_retry | funding_ports::evidence_failure_does_not_discard_newly_confirmed_coverage
    pub async fn reconcile(
        &self,
        mut state: SandboxBillingState,
        now: SystemTime,
    ) -> Result<(), FundingError> {
        // Excluded generations are admitted only by lifecycle callers, never a sweep.
        if !funding_rules::funding_sweep_due(state.unbilled_generation) {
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
        if funding_rules::funding_checkpoint_required(state.windows.len()) {
            self.state.checkpoint(&id, now).await?;
        }
        // Evidence outages must not discard a confirmed funding receipt.
        if let Err(error) = self.emit_evidence(&mut state, seconds(now)).await {
            if !funding_rules::funding_continue_evidence(&error) {
                return Err(error);
            }
            state.last_error = Some(error.to_string());
            self.state.save(&mut state).await?;
        }
        let observed = Allocation::from_sandbox(&sandbox);
        state.retained_disk_gib = observed.disk_gib;
        // Initial provisioning is admitted by its worker, never resurrected by this sweep.
        let sweep = funding_rules::sweep_allocation(
            generation(&sandbox),
            state.runtime_generation,
            sandbox.status,
            state.stopped,
            observed.running,
            observed.cpu_millis,
            observed.memory_mib,
            observed.disk_gib,
        );
        let result = if sweep.should_fund {
            let allocation = Allocation {
                running: sweep.running,
                cpu_millis: sweep.cpu_millis,
                memory_mib: sweep.memory_mib,
                disk_gib: sweep.disk_gib,
            };
            self.fund(&sandbox, &mut state, allocation, seconds(now))
                .await
        } else {
            Ok(())
        };
        if let Err(error) = result {
            self.failure(&sandbox, &mut state, &error, now).await?;
            return Err(error);
        }
        if let Some(receipt) = &state.current {
            if funding_rules::sweep_deadline(
                sweep.replacement_pending,
                sandbox.runtime.is_some(),
                state.stopped,
                receipt.covered_until,
                seconds(now),
            ) {
                let runtime = FundingRuntime::for_state(&state, &sandbox)?
                    .ok_or(FundingError::Conflict)?
                    .confirmed(receipt)?;
                if let Err(error) = self.control.deadline(runtime).await {
                    self.failure(&sandbox, &mut state, &error, now).await?;
                    return Err(error);
                }
            }
        }
        state.retry_at = funding_rules::funding_sweep_retry(seconds(now));
        self.state.save(&mut state).await
    }
}

#[async_trait]
impl SandboxFundingAdapter for ProviderFundingAdapter {
    // formal: blocked — Await intent persistence and provider recovery; confirmed_funding and funding_coverage_effect govern the receipt cutoff and deadline publication | funding_ports::reserve_is_durable_idempotent_and_renews_only_at_boundary
    async fn ensure_coverage(
        &self,
        sandbox: &Sandbox,
        now: SystemTime,
    ) -> Result<Option<u64>, FundingError> {
        let started = std::time::Instant::now();
        let generation = generation(sandbox);
        let mut state = match self.state.load(&sandbox.id).await? {
            Some(state) => state,
            None => {
                let mut state = SandboxBillingState::new(sandbox, generation);
                self.state.save(&mut state).await?;
                state
            }
        };
        match funding_rules::funding_admission(funding_rules::AdmissionFacts {
            subject_matches: funding_rules::funding_subject(
                &state.owner_id,
                &state.sandbox_id,
                sandbox.owner.as_str(),
                sandbox.id.as_str(),
            ),
            unbilled_generation: state.unbilled_generation,
            stopped: state.stopped,
            current_generation: state.runtime_generation,
            target_generation: generation,
            retry_at: state.retry_at,
            now: seconds(now),
            has_error: state.last_error.is_some(),
        }) {
            funding_rules::AdmissionDecision::Foreign => {
                return Err(FundingError::Invalid("funding owner changed".into()));
            }
            funding_rules::AdmissionDecision::Unbilled => return Ok(None),
            funding_rules::AdmissionDecision::Stopped => {
                return Err(FundingError::Unfunded(
                    "stopped compute requires a new runtime generation".into(),
                ));
            }
            funding_rules::AdmissionDecision::RetryScheduled => {
                return Err(FundingError::Retryable("funding retry is scheduled".into()));
            }
            funding_rules::AdmissionDecision::Fund => {}
        }
        if let Err(error) = self
            .fund(
                sandbox,
                &mut state,
                maximum_allocation(sandbox),
                seconds(now),
            )
            .await
        {
            self.failure(sandbox, &mut state, &error, now).await?;
            return Err(error);
        }
        use funding_rules::{ConfirmedFunding, FundingCoverageEffect};
        let until = match funding_rules::confirmed_funding(
            generation,
            state.unbilled_generation,
            state.current.as_ref().map(|receipt| receipt.covered_until),
        ) {
            ConfirmedFunding::Unbilled => return Ok(None),
            ConfirmedFunding::Missing => {
                return Err(FundingError::Invalid("funding receipt missing".into()));
            }
            ConfirmedFunding::Inspect { until } => until,
        };
        match funding_rules::funding_coverage_effect(
            state.coverage_start,
            until,
            seconds(now),
            started.elapsed().as_secs(),
            sandbox.runtime.is_some(),
        ) {
            FundingCoverageEffect::Expired => {
                return Err(FundingError::Retryable(
                    "confirmed coverage is not live".into(),
                ));
            }
            FundingCoverageEffect::Current => {}
            FundingCoverageEffect::PublishDeadline => {
                let receipt = state.current.as_ref().expect("confirmed funding receipt");
                let runtime = FundingRuntime::for_state(&state, sandbox)?
                    .ok_or(FundingError::Conflict)?
                    .confirmed(receipt)?;
                self.control.deadline(runtime).await?;
            }
        }
        Ok(Some(until))
    }

    // formal: blocked — Apply funding_settle after exact completion_state qualification, then await the fenced metadata save | funding_ports::stale_stop_callback_cannot_mark_new_generation_funding_stopped
    async fn settle(&self, sandbox: &Sandbox, now: SystemTime) -> Result<(), FundingError> {
        if let Some(mut state) = self.state.load(&sandbox.id).await? {
            let completion = runtime_scope::completion_state(&state, sandbox)?;
            if !funding_rules::funding_settle(completion, state.unbilled_generation) {
                return Ok(());
            }
            state.stopped = true;
            state.retry_at = seconds(now);
            self.state.save(&mut state).await?;
        }
        Ok(())
    }

    // formal: blocked — Use funding_count_completed for each outcome from the bounded asynchronous reconciliation stream | funding_ports::non_cohort_generation_remains_unbilled_across_retry_restart_and_sweep
    async fn renew_due(&self, now: SystemTime) -> Result<usize, FundingError> {
        use futures_util::{StreamExt, stream};
        let states = self.state.due(seconds(now)).await?;
        let mut results = stream::iter(states.into_iter().map(|state| self.reconcile(state, now)))
            .buffer_unordered(16);
        let mut completed = 0;
        while let Some(result) = results.next().await {
            completed = funding_rules::funding_count_completed(completed, result.is_ok());
            if let Err(error) = result {
                tracing::warn!(target: "cma::sandbox::funding", %error, "Sandbox funding reconciliation will retry");
            }
        }
        Ok(completed)
    }
}

pub struct FundingRenewalWorker {
    adapter: Arc<dyn SandboxFundingAdapter>,
}
impl FundingRenewalWorker {
    // formal: no decision — Retain the supplied funding adapter
    pub fn new(adapter: Arc<dyn SandboxFundingAdapter>) -> Self {
        Self { adapter }
    }
    // formal: blocked — Tokio interval and shutdown-select ordering around asynchronous funding reconciliation | funding_ports::funding_sweep_shutdown_cancels_pending_wait_without_an_extra_tick
    pub fn spawn(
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
                                if let Err(error) = result { tracing::warn!(target: "cma::sandbox::funding", %error, "Sandbox funding sweep failed"); }
                            }
                        }
                    }
                }
            }
        })
    }
}

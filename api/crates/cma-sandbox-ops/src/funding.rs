//! Finite, recoverable funding. Lifecycle callers only see provider-neutral ports.
use crate::funding_rules;
use async_trait::async_trait;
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

    // formal: blocked — Async durable retry metadata save and pause dispatch under the retained runtime scope | funding_ports::old_reservation_recovery_failure_cannot_pause_a_replacement_runtime
    async fn failure(
        &self,
        sandbox: &Sandbox,
        state: &mut SandboxBillingState,
        error: &FundingError,
        now: SystemTime,
    ) -> Result<(), FundingError> {
        let conflict = matches!(error, FundingError::Conflict);
        let rate_limit = match error {
            FundingError::RateLimited(delay) => Some(*delay),
            _ => None,
        };
        // Stagger ordinary retries using the persisted operation identity.
        let seed = if conflict || rate_limit.is_some() {
            0
        } else {
            state.operation_id.bytes().map(u64::from).sum()
        };
        let Some((attempts, retry_at)) =
            funding_rules::failure_retry(conflict, state.attempts, rate_limit, seed, seconds(now))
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

    /// Reconcile a snapshot selected by the funding state store under its save fence.
    // formal: blocked — Async state recovery, checkpoint, evidence and renewal scheduling with legacy Sandbox allocation | funding_ports::evidence_failure_does_not_discard_newly_confirmed_coverage
    pub async fn reconcile(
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
        // Initial provisioning is admitted by its worker, never resurrected by this sweep.
        let sweep = funding_rules::sweep_allocation(
            generation(&sandbox),
            state.runtime_generation,
            matches!(
                sandbox.status,
                layer2_core::sandbox::SandboxStatus::Reviving
                    | layer2_core::sandbox::SandboxStatus::Rotating
            ),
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
        state.retry_at = seconds(now).saturating_add(5);
        self.state.save(&mut state).await
    }
}

#[async_trait]
impl SandboxFundingAdapter for ProviderFundingAdapter {
    // formal: blocked — Async intent persistence, exact provider request recovery, fresh clock sample and deadline effect use the proved admission and coverage rules | funding_ports::reserve_is_durable_idempotent_and_renews_only_at_boundary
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
        if state.unbilled_generation == Some(generation) {
            return Ok(None);
        }
        let receipt = state
            .current
            .as_ref()
            .ok_or_else(|| FundingError::Invalid("funding receipt missing".into()))?;
        let observed_now = seconds(now).saturating_add(started.elapsed().as_secs());
        if !funding_rules::funding_live(state.coverage_start, receipt.covered_until, observed_now) {
            return Err(FundingError::Retryable(
                "confirmed coverage is not live".into(),
            ));
        }
        if sandbox.runtime.is_some() {
            let runtime = FundingRuntime::for_state(&state, sandbox)?
                .ok_or(FundingError::Conflict)?
                .confirmed(receipt)?;
            self.control.deadline(runtime).await?;
        }
        Ok(Some(receipt.covered_until))
    }

    // formal: blocked — Async compare-and-swap save of stopped metadata after exact completion qualification | funding_ports::stale_stop_callback_cannot_mark_new_generation_funding_stopped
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

    // formal: blocked — Async bounded stream polls reconciliations and counts successful results | funding_ports::non_cohort_generation_remains_unbilled_across_retry_restart_and_sweep
    async fn renew_due(&self, now: SystemTime) -> Result<usize, FundingError> {
        use futures_util::{stream, StreamExt};
        let states = self.state.due(seconds(now)).await?;
        let mut results = stream::iter(states.into_iter().map(|state| self.reconcile(state, now)))
            .buffer_unordered(16);
        let mut completed = 0;
        while let Some(result) = results.next().await {
            match result {
                Ok(()) => completed += 1,
                Err(error) => {
                    tracing::warn!(target: "cma::sandbox::funding", %error, "Sandbox funding reconciliation will retry")
                }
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

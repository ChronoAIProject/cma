//! Process-local stop-loss state. Providers supply opaque boot/process identities
//! and content-free termination evidence; durable work remains authoritative.
use std::{
    collections::BTreeMap,
    sync::Mutex,
    time::{Duration, SystemTime},
};

use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_contract::error::RuntimeStartupFailureClass;
use tokio::time::Instant;

use super::{
    startup_breaker_policy::{
        startup_boot_replaced, startup_count_failure, startup_delivery_pending,
        startup_evidence_needed, startup_fast_failure, startup_incarnation_matches,
        startup_probe_backoff, startup_probe_pending, startup_record_eviction,
        startup_record_matches, startup_recovery_history, startup_replace_delivery,
        startup_restart_limit, startup_waiting_matches, FIRST_PROBE_SECONDS,
    },
    startup_termination::{
        system_time_nanos, StartupHistory, StartupIncarnation, StartupTermination,
    },
};

const FIRST_PROBE: Duration = Duration::from_secs(FIRST_PROBE_SECONDS);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeStartupFailure {
    pub class: RuntimeStartupFailureClass,
    pub consecutive: u32,
    probe: Option<RuntimeStartupProbe>,
}

/// Advisory scheduling evidence from the process that owns the startup breaker.
/// The deadline uses that process's monotonic clock and is never persisted.
#[derive(Clone, PartialEq, Eq)]
pub struct RuntimeStartupProbe {
    pub runtime: RuntimeHandle,
    pub sandbox_id: String,
    pub generation: u64,
    pub next_probe_at: Instant,
}

impl std::fmt::Debug for RuntimeStartupProbe {
    // formal: no decision — Format the existing probe or failure representation.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeStartupProbe")
            .finish_non_exhaustive()
    }
}

impl RuntimeStartupFailure {
    pub const START_LIMIT: u32 = super::startup_breaker_policy::START_LIMIT;

    // formal: no decision — Construct the same failure without a probe.
    pub fn new(class: RuntimeStartupFailureClass, consecutive: u32) -> Self {
        Self {
            class,
            consecutive,
            probe: None,
        }
    }

    // formal: no decision — Attach the same process-local probe.
    pub fn with_probe(mut self, probe: RuntimeStartupProbe) -> Self {
        self.probe = Some(probe);
        self
    }

    // formal: no decision — Borrow the existing optional probe.
    pub fn probe(&self) -> Option<&RuntimeStartupProbe> {
        self.probe.as_ref()
    }
}

impl std::fmt::Display for RuntimeStartupFailure {
    // formal: no decision — Format the existing probe or failure representation.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}; consecutive={}", self.class, self.consecutive)
    }
}

#[derive(Default)]
pub struct StartupBreaker {
    entries: Mutex<BTreeMap<RuntimeHandle, StartupRecord>>,
}

struct StartupRecord {
    sandbox_id: String,
    generation: u64,
    boot: String,
    last_delivery: Option<Delivery>,
    recovery_incarnation: Option<StartupIncarnation>,
    failure: RuntimeStartupFailure,
    next_probe: Option<Instant>,
    probe_interval_seconds: u64,
}

impl StartupRecord {
    // formal: no decision — Attach the original record and exact deadline to its existing failure.
    fn failure_at(&self, handle: &RuntimeHandle, next_probe_at: Instant) -> RuntimeStartupFailure {
        self.failure.clone().with_probe(RuntimeStartupProbe {
            runtime: handle.clone(),
            sandbox_id: self.sandbox_id.clone(),
            generation: self.generation,
            next_probe_at,
        })
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Delivery {
    incarnation: StartupIncarnation,
    delivered_at: SystemTime,
    inspected: bool,
}

impl StartupBreaker {
    // formal: blocked — Check the recovery threshold before consulting the live record. | Process-local mutex and Runtime-handle map | Learn only from a high-restart incarnation with no existing record. | agent_sandbox::startup_breaker::tests::desktop_budget_85s_crash_trips_and_maintains_breaker_instead_of_clearing
    pub fn needs_recovery(&self, handle: &RuntimeHandle, incarnation: &StartupIncarnation) -> bool {
        startup_restart_limit(incarnation.restart)
            && !self.entries.lock().unwrap().contains_key(handle)
    }

    /// Qualifying history can shorten relearning after a freshly acknowledged
    /// failed startup. The ordinary first adoption can still prove serving.
    // formal: blocked — Retain qualifying history only for an unknown Runtime. | Process-local mutex and bounded ordered map | Check duration and restart first, then retain the exact incarnation without replacing existing work. | agent_sandbox::startup_breaker::tests::desktop_budget_85s_crash_trips_and_maintains_breaker_instead_of_clearing
    pub fn recover(
        &self,
        handle: &RuntimeHandle,
        incarnation: &StartupIncarnation,
        sandbox_id: String,
        generation: u64,
        history: StartupHistory,
    ) {
        if !startup_recovery_history(incarnation.restart, history.duration.as_nanos()) {
            return;
        }
        let mut entries = self.entries.lock().unwrap();
        if entries.contains_key(handle) {
            return;
        }
        if startup_record_eviction(entries.len(), false) {
            entries.pop_first();
        }
        let record = StartupRecord {
            sandbox_id,
            generation,
            boot: incarnation.boot.clone(),
            last_delivery: None,
            recovery_incarnation: Some(incarnation.clone()),
            failure: RuntimeStartupFailure::new(history.class, 0),
            next_probe: None,
            probe_interval_seconds: FIRST_PROBE_SECONDS,
        };
        entries.insert(handle.clone(), record);
    }

    // formal: blocked — Remove the exact Runtime's record. | Process-local mutex, map and metrics | Record a closure only after removing an open record. | agent_sandbox::startup_breaker::tests::boot_reset_forgetting_and_eviction_keep_state_bounded
    pub fn reset(&self, handle: &RuntimeHandle) {
        if let Some(record) = self.entries.lock().unwrap().remove(handle) {
            if record.next_probe.is_some() {
                transition(&record, "closed");
            }
        }
    }

    // formal: blocked — Remove a record only after observing a different boot. | Process-local mutex, map and metrics | Keep the original record and its pending work when the boot matches. | agent_sandbox::startup_breaker::tests::boot_reset_forgetting_and_eviction_keep_state_bounded
    pub fn reset_boot(&self, handle: &RuntimeHandle, boot: &str) {
        let mut entries = self.entries.lock().unwrap();
        if startup_boot_replaced(entries.get(handle).map(|record| record.boot.as_str()), boot) {
            let record = entries.remove(handle).unwrap();
            if record.next_probe.is_some() {
                transition(&record, "closed");
            }
        }
    }

    // formal: blocked — Read the exact current failure and scheduled probe. | Process-local mutex and ordered map | Return a probe only for an open record. | agent_sandbox::startup_breaker::tests::three_failed_incarnations_open_and_concurrent_admission_claims_one_probe
    pub fn failure(&self, handle: &RuntimeHandle) -> Option<RuntimeStartupFailure> {
        self.entries.lock().unwrap().get(handle).and_then(|record| {
            record
                .next_probe
                .map(|next| record.failure_at(handle, next))
        })
    }

    // formal: blocked — Report the same hold only before its original probe deadline. | Tokio monotonic clock, process-local mutex and metrics | Read without claiming or moving the probe. | agent_sandbox::startup_breaker::tests::three_failed_incarnations_open_and_concurrent_admission_claims_one_probe
    pub fn hold_before_wait(&self, handle: &RuntimeHandle) -> Option<RuntimeStartupFailure> {
        let entries = self.entries.lock().unwrap();
        let record = entries.get(handle)?;
        let next = record.next_probe?;
        startup_probe_pending(
            next.checked_duration_since(Instant::now())
                .map(|left| left.as_nanos()),
        )
        .then(|| suppressed(record.failure_at(handle, next)))
    }

    // formal: blocked — Read the original uninspected delivery for the same boot. | Process-local mutex and Runtime-handle map | Use both process IDs and both restart counts from the observed delivery and incarnation. | agent_sandbox::startup_breaker::tests::concurrent_observations_and_late_duplicate_acknowledgements_count_one_failed_incarnation
    pub fn evidence_needed(
        &self,
        handle: &RuntimeHandle,
        current: &StartupIncarnation,
    ) -> Option<Delivery> {
        let entries = self.entries.lock().unwrap();
        let record = entries.get(handle)?;
        let delivery = record.last_delivery.as_ref()?;
        startup_evidence_needed(
            &record.boot,
            &current.boot,
            delivery.inspected,
            (&delivery.incarnation.process, delivery.incarnation.restart),
            (&current.process, current.restart),
        )
        .then(|| delivery.clone())
    }

    // formal: blocked — Check the exact Runtime record for an uninspected delivery. | Process-local mutex and Runtime-handle map | Missing records and missing deliveries do not permit inspection. | agent_sandbox::startup_breaker::tests::waiting_crash_evidence_opens_breaker_only_for_matching_uninspected_process
    pub fn has_uninspected_delivery(&self, handle: &RuntimeHandle) -> bool {
        let entries = self.entries.lock().unwrap();
        startup_delivery_pending(
            entries
                .get(handle)
                .and_then(|record| record.last_delivery.as_ref())
                .map(|delivery| delivery.inspected),
        )
    }

    // formal: blocked — Select the exact uninspected delivery for waiting termination evidence. | Process-local mutex and original termination observation | Preserve absent evidence and recheck the captured delivery when committing the observation. | agent_sandbox::startup_breaker::tests::waiting_crash_evidence_opens_breaker_only_for_matching_uninspected_process
    pub fn observe_waiting(
        &self,
        handle: &RuntimeHandle,
        boot: &str,
        evidence: Option<StartupTermination>,
    ) {
        let Some(evidence) = evidence else {
            return;
        };
        let delivered = {
            let entries = self.entries.lock().unwrap();
            let Some(record) = entries.get(handle) else {
                return;
            };
            let Some(delivery) = record.last_delivery.as_ref() else {
                return;
            };
            if !startup_waiting_matches(
                &record.boot,
                boot,
                delivery.inspected,
                &delivery.incarnation.process,
                &evidence.process,
            ) {
                return;
            }
            delivery.clone()
        };
        self.observe(handle, &delivered, Some(evidence));
    }

    // formal: blocked — Commit a termination against the still-current acknowledged delivery. | Process-local mutex, exact delivery equality, wall clock and metrics | Classify the actual process, failure and full timestamp difference before updating the same failure counter under the lock. | agent_sandbox::startup_breaker::tests::concurrent_observations_and_late_duplicate_acknowledgements_count_one_failed_incarnation
    pub fn observe(
        &self,
        handle: &RuntimeHandle,
        delivered: &Delivery,
        evidence: Option<StartupTermination>,
    ) {
        let mut entries = self.entries.lock().unwrap();
        let Some(record) = entries.get_mut(handle) else {
            return;
        };
        // A concurrent reset or successful serving proof invalidates the read.
        if record.last_delivery.as_ref() != Some(delivered) {
            return;
        }
        let fast = evidence.filter(|evidence| {
            startup_fast_failure(
                &delivered.incarnation.process,
                &evidence.process,
                evidence.failed,
                system_time_nanos(evidence.finished_at) - system_time_nanos(delivered.delivered_at),
            )
        });
        let Some(fast) = fast else {
            if record.next_probe.is_some() {
                transition(record, "closed");
            }
            entries.remove(handle);
            return;
        };
        record.last_delivery.as_mut().unwrap().inspected = true;
        let relearned = record
            .recovery_incarnation
            .take()
            .is_some_and(|incarnation| {
                startup_incarnation_matches(
                    incarnation_key(&incarnation),
                    incarnation_key(&delivered.incarnation),
                )
            });
        let (count, open) = startup_count_failure(
            record.failure.consecutive,
            relearned,
            record.next_probe.is_some(),
        );
        record.failure.consecutive = count;
        record.failure.class = fast.class;
        if open {
            record.probe_interval_seconds = FIRST_PROBE_SECONDS;
            record.next_probe = Some(Instant::now() + FIRST_PROBE);
            transition(record, "opened");
        }
    }

    // formal: blocked — Claim the due probe while holding the same lock as the deadline read. | Tokio monotonic clock, process-local mutex and metrics | Retain the current hold before the deadline and persist the capped interval before admitting the probe. | agent_sandbox::startup_breaker::tests::three_failed_incarnations_open_and_concurrent_admission_claims_one_probe
    pub fn admit(&self, handle: &RuntimeHandle) -> Result<(), RuntimeStartupFailure> {
        let mut entries = self.entries.lock().unwrap();
        let Some(record) = entries.get_mut(handle) else {
            return Ok(());
        };
        let Some(next) = record.next_probe else {
            return Ok(());
        };
        let now = Instant::now();
        if startup_probe_pending(next.checked_duration_since(now).map(|left| left.as_nanos())) {
            return Err(suppressed(record.failure_at(handle, next)));
        }
        // Claim before delivery, including failed or unacknowledged probes.
        record.probe_interval_seconds = startup_probe_backoff(record.probe_interval_seconds);
        record.next_probe = Some(now + Duration::from_secs(record.probe_interval_seconds));
        transition(record, "probe");
        Ok(())
    }

    // formal: blocked — Record an acknowledged delivery against its exact boot, Sandbox and generation. | Process-local mutex, ordered eviction and typed startup identity | Preserve the newest incarnation and keep duplicate acknowledgements from rearming inspected evidence. | agent_sandbox::startup_breaker::tests::concurrent_observations_and_late_duplicate_acknowledgements_count_one_failed_incarnation
    pub fn delivered(
        &self,
        handle: &RuntimeHandle,
        incarnation: StartupIncarnation,
        sandbox_id: String,
        generation: u64,
        delivered_at: SystemTime,
    ) {
        let mut entries = self.entries.lock().unwrap();
        if startup_record_eviction(entries.len(), entries.contains_key(handle)) {
            entries.pop_first();
        }
        let delivery = Delivery {
            incarnation: incarnation.clone(),
            delivered_at,
            inspected: false,
        };
        if let Some(record) = entries.get_mut(handle).filter(|record| {
            startup_record_matches(
                (&record.boot, &record.sandbox_id, record.generation),
                (&incarnation.boot, &sandbox_id, generation),
            )
        }) {
            // Duplicate acknowledgements are still delivered normally. They
            // must not re-arm an already inspected failure of this incarnation
            // or replace evidence of a newer acknowledged incarnation.
            if record.recovery_incarnation.as_ref().is_some_and(|prior| {
                !startup_incarnation_matches(incarnation_key(prior), incarnation_key(&incarnation))
            }) {
                record.recovery_incarnation = None;
            }
            if startup_replace_delivery(
                record
                    .last_delivery
                    .as_ref()
                    .map(|previous| incarnation_key(&previous.incarnation)),
                incarnation_key(&incarnation),
            ) {
                record.last_delivery = Some(delivery);
            }
        } else {
            entries.insert(
                handle.clone(),
                StartupRecord {
                    sandbox_id,
                    generation,
                    boot: incarnation.boot,
                    last_delivery: Some(delivery),
                    recovery_incarnation: None,
                    failure: RuntimeStartupFailure::new(
                        RuntimeStartupFailureClass::ExitedBeforeServing,
                        0,
                    ),
                    next_probe: None,
                    probe_interval_seconds: FIRST_PROBE_SECONDS,
                },
            );
        }
    }
}

// formal: no decision — Borrow every field of the actual startup incarnation.
fn incarnation_key(incarnation: &StartupIncarnation) -> (&str, &str, u32) {
    (&incarnation.boot, &incarnation.process, incarnation.restart)
}

// formal: blocked — Count the original typed suppression before returning its unchanged failure. | Metrics counter | Preserve the failure class label and probe contents. | agent_sandbox::startup_breaker::tests::three_failed_incarnations_open_and_concurrent_admission_claims_one_probe
fn suppressed(failure: RuntimeStartupFailure) -> RuntimeStartupFailure {
    metrics::counter!("cma_runtime_startup_breaker_suppressed_total",
        "class" => failure.class.as_str())
    .increment(1);
    failure
}

// formal: blocked — Record the existing transition and its content-free class. | Metrics and tracing | Preserve the warning for open and close and the counter for every transition. | agent_sandbox::startup_breaker::tests::three_failed_incarnations_open_and_concurrent_admission_claims_one_probe
fn transition(record: &StartupRecord, transition: &'static str) {
    metrics::counter!("cma_runtime_startup_breaker_transitions_total",
        "transition" => transition, "class" => record.failure.class.as_str())
    .increment(1);
    if transition != "probe" {
        tracing::warn!(parent: None, sandbox_id = %record.sandbox_id,
            class = record.failure.class.as_str(), transition,
            "runtime startup breaker transition");
    }
}

#[cfg(test)]
#[path = "startup_breaker_tests.rs"]
mod tests;

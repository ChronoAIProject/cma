//! One process-local authority; ordinary admission cannot spend continuity reserve.
pub mod admission;
mod queue;
#[cfg(test)]
mod tests;

use super::capacity_config_rules::usable_capacity;
pub use super::capacity_model::RuntimeCapacityConfig;
use super::capacity_model::RuntimeWorkloadScope;
use admission::{
    immediate_capacity_attempt, proves_capacity_request, request_capacity_kind,
    reserve_allows_attempt,
};
pub use cma_runtime_wire::runtime_failure::capacity::{
    RuntimeCapacityFailure, RuntimeCapacityKind as RuntimePermitKind, RuntimeCapacityReason,
    RuntimeWorkloadClass,
};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore};

/// Inject the same authority into every native client in one serving process.
#[derive(Debug)]
pub struct RuntimeCapacityAuthority {
    config: RuntimeCapacityConfig,
    streams: Arc<Semaphore>,
    requests: Arc<Semaphore>,
    peak_requests_in_use: AtomicUsize,
    state: Mutex<State>,
    wake: Notify,
}

#[derive(Debug, Default)]
struct State {
    queue: VecDeque<u64>,
    next_ticket: u64,
    privileged_waiters: usize,
}

/// Ownership covers exactly one stream lifetime or one request operation.
#[derive(Debug)]
pub struct RuntimePermit {
    permit: Option<OwnedSemaphorePermit>,
    authority: Arc<RuntimeCapacityAuthority>,
    kind: RuntimePermitKind,
}

impl RuntimePermit {
    // formal: core — Check pointer identity of the original authority and the stored permit kind. | agent_sandbox::capacity::admission::proves_capacity_request
    pub fn proves_request(&self, authority: &Arc<RuntimeCapacityAuthority>) -> bool {
        proves_capacity_request(self.kind, Arc::ptr_eq(&self.authority, authority))
    }
}

impl Drop for RuntimePermit {
    // formal: no decision — Release the held permit under the existing lock and notify waiters.
    fn drop(&mut self) {
        let _state = self
            .authority
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        drop(self.permit.take());
        self.authority.record_occupancy(self.kind);
        self.authority.wake.notify_waiters();
    }
}

impl RuntimeCapacityAuthority {
    // formal: core — Initialize the authority using the checked deployment limits and record their usable capacity. | agent_sandbox::capacity_config_rules::configuration_fault
    pub fn new(config: RuntimeCapacityConfig) -> Result<Arc<Self>, String> {
        let config = config.validate()?;
        let authority = Arc::new(Self {
            streams: Arc::new(Semaphore::new(config.stream_limit)),
            requests: Arc::new(Semaphore::new(config.request_limit)),
            peak_requests_in_use: AtomicUsize::new(0),
            config,
            state: Mutex::new(State::default()),
            wake: Notify::new(),
        });
        for kind in [RuntimePermitKind::Stream, RuntimePermitKind::Request] {
            let (limit, reserve) = authority.limits(kind);
            for (scope, value) in [
                ("physical", limit),
                ("reserve", reserve),
                ("usable", usable_capacity(limit, reserve)),
            ] {
                metrics::gauge!("cma_adapter_runtime_capacity", "kind" => kind.label(), "scope" => scope).set(value as f64);
            }
            authority.record_occupancy(kind);
        }
        authority.record_queue(0);
        Ok(authority)
    }

    // formal: no decision — Return the stored configuration.
    pub fn config(&self) -> RuntimeCapacityConfig {
        self.config
    }

    // formal: no decision — Read the stream semaphore.
    pub fn available_streams(&self) -> usize {
        self.streams.available_permits()
    }

    // formal: no decision — Read the request semaphore.
    pub fn available_requests(&self) -> usize {
        self.requests.available_permits()
    }

    /// Read the highest number of request permits held simultaneously.
    // formal: no decision — Load the recorded request peak.
    pub fn peak_requests_in_use(&self) -> usize {
        self.peak_requests_in_use.load(Ordering::SeqCst)
    }

    // formal: core — Select the configured limit and reserve for the requested kind. | agent_sandbox::capacity::admission::request_capacity_kind
    fn limits(&self, kind: RuntimePermitKind) -> (usize, usize) {
        if request_capacity_kind(kind) {
            (self.config.request_limit, self.config.request_reserve)
        } else {
            (self.config.stream_limit, self.config.stream_reserve)
        }
    }

    // formal: core — Select the semaphore for the requested kind. | agent_sandbox::capacity::admission::request_capacity_kind
    fn semaphore(&self, kind: RuntimePermitKind) -> &Arc<Semaphore> {
        if request_capacity_kind(kind) {
            &self.requests
        } else {
            &self.streams
        }
    }

    /// Protect Continuity and Control request capacity from unpooled burst
    /// operations (such as concurrent `open_agent_complete` calls) within the
    /// existing physical request cap, even when explicit `request_reserve` is 0.
    // formal: core — Compute unpooled request headroom from the stored configuration. | agent_sandbox::capacity_config_rules::unpooled_request_reserve
    fn unpooled_request_reserve(&self) -> usize {
        self.config.unpooled_request_reserve()
    }

    // Caller holds state: checking reserve and physical acquisition is atomic.
    // formal: core — Use the reserve of the requested capacity kind before taking a permit. | agent_sandbox::capacity::admission::reserve_allows_attempt
    fn take(
        self: &Arc<Self>,
        kind: RuntimePermitKind,
        class: RuntimeWorkloadClass,
    ) -> Option<RuntimePermit> {
        self.take_with_reserve(kind, class, self.limits(kind).1)
    }

    // Caller holds state: checking reserve and physical acquisition is atomic.
    // formal: core — Check the observed availability before asking the semaphore for a permit. | agent_sandbox::capacity::admission::reserve_allows_attempt
    fn take_with_reserve(
        self: &Arc<Self>,
        kind: RuntimePermitKind,
        class: RuntimeWorkloadClass,
        ordinary_reserve: usize,
    ) -> Option<RuntimePermit> {
        let semaphore = self.semaphore(kind);
        if !reserve_allows_attempt(class, semaphore.available_permits(), ordinary_reserve) {
            return None;
        }
        let permit = semaphore.clone().try_acquire_owned().ok()?;
        self.record_occupancy(kind);
        metrics::counter!("cma_adapter_runtime_acquisitions_total", "kind" => kind.label(), "class" => class.label(), "outcome" => "acquired").increment(1);
        Some(RuntimePermit {
            permit: Some(permit),
            authority: self.clone(),
            kind,
        })
    }

    // formal: core — Observe the queue and priority count under the lock before attempting immediate admission. | agent_sandbox::capacity::admission::immediate_capacity_attempt
    pub fn try_acquire(
        self: &Arc<Self>,
        kind: RuntimePermitKind,
        class: RuntimeWorkloadClass,
    ) -> Result<RuntimePermit, RuntimeCapacityFailure> {
        let class = class.effective();
        let state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let may_take =
            immediate_capacity_attempt(kind, class, state.queue.len(), state.privileged_waiters);
        if may_take {
            if let Some(permit) = self.take(kind, class) {
                return Ok(permit);
            }
        }
        Err(self.refuse(kind, class, RuntimeCapacityReason::Exhausted))
    }

    // formal: no decision — Construct and record the supplied refusal kind, class and reason.
    fn refuse(
        &self,
        kind: RuntimePermitKind,
        class: RuntimeWorkloadClass,
        reason: RuntimeCapacityReason,
    ) -> RuntimeCapacityFailure {
        let failure = RuntimeCapacityFailure {
            kind,
            class,
            reason,
        };
        metrics::counter!("cma_adapter_runtime_refusals_total", "kind" => kind.label(), "class" => class.label(), "reason" => reason.label()).increment(1);
        failure
    }

    // formal: core — Derive occupancy from the selected limit and semaphore observation. | agent_sandbox::capacity_config_rules::usable_capacity
    fn record_occupancy(&self, kind: RuntimePermitKind) {
        let available = self.semaphore(kind).available_permits();
        let in_use = usable_capacity(self.limits(kind).0, available);
        if request_capacity_kind(kind) {
            self.peak_requests_in_use
                .fetch_max(in_use, Ordering::SeqCst);
        }
        metrics::gauge!("cma_adapter_runtime_permits_in_use", "kind" => kind.label())
            .set(in_use as f64);
        metrics::gauge!("cma_adapter_runtime_permits_available", "kind" => kind.label())
            .set(available as f64);
    }

    // formal: no decision — Publish the supplied queue length.
    fn record_queue(&self, depth: usize) {
        metrics::gauge!("cma_adapter_runtime_queue_depth", "kind" => "request").set(depth as f64);
    }
}

use std::time::Duration;

use std::future::Future;

use cma_runtime_wire::runtime_failure::capacity::{
    RuntimeCapacityFailure, RuntimeCapacityKind, RuntimeCapacityReason, RuntimeWorkloadClass,
};

use super::capacity_config_rules::{
    configuration_fault, default_request_reserve, required_ready_count, session_reserve,
    unpooled_request_reserve, usable_capacity, CapacityBounds, CapacityConfigurationError,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("capacity_model_spec.rs");

tokio::task_local! { static WORKLOAD: RuntimeWorkloadClass; }

/// Process-local workload admission for Runtime Wire's neutral workload class.
pub trait RuntimeWorkloadScope: Sized {
    /// Carry the effective admitted class through the supplied future.
    fn scope<F: Future>(self, future: F) -> impl Future<Output = F::Output>;

    /// Apply the current task-local class to ordinary nested calls.
    fn effective(self) -> RuntimeWorkloadClass;
}

impl RuntimeWorkloadScope for RuntimeWorkloadClass {
    // formal: core — Select the effective class at poll time before installing the task-local scope. | agent_sandbox::capacity_model::effective_workload_class
    fn scope<F: Future>(self, future: F) -> impl Future<Output = F::Output> {
        async move { WORKLOAD.scope(self.effective(), future).await }
    }

    // formal: core — Read the active task-local class once and use the original requested class. | agent_sandbox::capacity_model::effective_workload_class
    fn effective(self) -> RuntimeWorkloadClass {
        effective_workload_class(self, WORKLOAD.try_with(|class| *class).ok())
    }
}

/// Only ordinary nested operations inherit the class of their enclosing scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    effective_workload_rule(requested, scoped, result),
))]
pub fn effective_workload_class(
    requested: RuntimeWorkloadClass,
    scoped: Option<RuntimeWorkloadClass>,
) -> RuntimeWorkloadClass {
    if matches!(requested, RuntimeWorkloadClass::Ordinary) {
        match scoped {
            Some(class) => class,
            None => requested,
        }
    } else {
        requested
    }
}

/// Deployment policy. Validation maxima are not qualified operating values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuntimeCapacityConfig {
    pub stream_limit: usize,
    pub request_limit: usize,
    pub stream_reserve: usize,
    pub request_reserve: usize,
    /// Physical native HTTP sessions, shared by pooled and ephemeral requests.
    pub native_http_session_limit: usize,
    /// Headroom for ownership inside the physical session pool.
    pub native_http_session_reserve: usize,
    pub request_queue_limit: usize,
    pub request_queue_max_wait: Duration,
}
impl Default for RuntimeCapacityConfig {
    // formal: no decision — Return the literal deployment defaults.
    fn default() -> Self {
        Self {
            stream_limit: 64,
            request_limit: 32,
            stream_reserve: 0,
            request_reserve: Self::DEFAULT_REQUEST_RESERVE,
            native_http_session_limit: Self::NATIVE_HTTP_SESSION_LIMIT,
            native_http_session_reserve: 0,
            request_queue_limit: 0,
            request_queue_max_wait: Duration::from_secs(1),
        }
    }
}
impl RuntimeCapacityConfig {
    pub const NATIVE_HTTP_SESSION_LIMIT: usize = 16;
    pub const MAX_NATIVE_HTTP_SESSIONS: usize = 128;
    pub const OWNERSHIP_SESSION_RESERVE_FLOOR: usize = 4;

    // formal: core — Clamp the original configured headroom to the ownership reserve bounds. | agent_sandbox::capacity_config_rules::session_reserve
    pub fn effective_session_reserve(configured: usize) -> usize {
        session_reserve(configured)
    }

    // formal: core — Keep one request slot free while applying the configured and default headroom. | agent_sandbox::capacity_config_rules::unpooled_request_reserve
    pub fn unpooled_request_reserve(&self) -> usize {
        unpooled_request_reserve(self.request_limit, self.request_reserve)
    }

    pub const DEFAULT_REQUEST_RESERVE: usize = 8;

    /// Default Continuity/Control request headroom for a configured limit when
    /// no explicit reserve was provided, keeping small limits (1..=8) valid.
    // formal: core — Apply the default headroom rule to the original request limit. | agent_sandbox::capacity_config_rules::default_request_reserve
    pub fn default_request_reserve_for(request_limit: usize) -> usize {
        default_request_reserve(request_limit)
    }

    // formal: core — Project the original deployed limits and preserve the first invalid setting's error. | agent_sandbox::capacity_config_rules::configuration_fault
    pub fn validate(self) -> Result<Self, String> {
        let bounds = CapacityBounds {
            stream_limit: self.stream_limit,
            stream_reserve: self.stream_reserve,
            request_limit: self.request_limit,
            request_reserve: self.request_reserve,
            session_limit: self.native_http_session_limit,
            session_reserve: self.native_http_session_reserve,
            queue_limit: self.request_queue_limit,
            queue_wait_ns: self.request_queue_max_wait.as_nanos(),
        };
        let Some(error) = configuration_fault(bounds) else {
            return Ok(self);
        };
        use CapacityConfigurationError::*;
        Err(match error {
            StreamLimit => "runtime stream limit must be 1..4096",
            StreamReserve => "runtime stream reserve must be less than its limit",
            RequestLimit => "runtime request limit must be 1..4096",
            RequestReserve => "runtime request reserve must be less than its limit",
            SessionLimit => "runtime native HTTP session limit must be 16..128",
            SessionReserve => "runtime native HTTP session reserve must be 0..15",
            QueueLimit => "runtime request queue limit must be 0..1024",
            QueueWait => "runtime request queue wait must be 1..60000 milliseconds",
        }
        .into())
    }

    // formal: core — Compute usable capacity from the original stream limit and reserve. | agent_sandbox::capacity_config_rules::usable_capacity
    pub fn usable_streams(self) -> usize {
        usable_capacity(self.stream_limit, self.stream_reserve)
    }

    // formal: core — Compute usable capacity from the original request limit and reserve. | agent_sandbox::capacity_config_rules::usable_capacity
    pub fn usable_requests(self) -> usize {
        usable_capacity(self.request_limit, self.request_reserve)
    }

    /// Uniform placement assumption; this does not discover or admit a fleet.
    // formal: core — Round each demand by its validated usable capacity and add one spare. | agent_sandbox::capacity_config_rules::required_ready_count
    pub fn required_ready_instances(
        self,
        active: usize,
        concurrent_requests: usize,
    ) -> Result<usize, String> {
        self.validate()?;
        required_ready_count(
            active.div_ceil(self.usable_streams()),
            concurrent_requests.div_ceil(self.usable_requests()),
        )
        .ok_or_else(|| "runtime capacity arithmetic overflow".into())
    }
}

/// Attribute a native HTTP session refusal to the original workload class.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    native_http_capacity_rule(class, result),
))]
pub fn native_http_refusal(class: RuntimeWorkloadClass) -> RuntimeCapacityFailure {
    RuntimeCapacityFailure {
        kind: RuntimeCapacityKind::Request,
        class,
        reason: RuntimeCapacityReason::NativeHttpSessions,
    }
}

// formal: core — Construct the proved failure and record its exact capacity, workload and reason labels. | agent_sandbox::capacity_model::native_http_refusal
pub fn native_http_sessions(class: RuntimeWorkloadClass) -> RuntimeCapacityFailure {
    let failure = native_http_refusal(class);
    metrics::counter!(
        "cma_adapter_runtime_refusals_total",
        "kind" => failure.kind.label(),
        "class" => failure.class.label(),
        "reason" => failure.reason.label()
    )
    .increment(1);
    failure
}

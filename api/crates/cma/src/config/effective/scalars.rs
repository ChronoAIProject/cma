//! Bounded scalar projections of the parsed server, rate and execution settings.

use super::*;
use std::time::Duration;

macro_rules! declare_scalars {
    ($($name:ident : $ty:ty = $kind:ident / $binding:ident, $scope:ident, $execution:expr, $backend_free:expr;)*) => {
        cma_effective_config::settings! { DESCRIPTORS {
            $($name: $ty = Setting::$kind(stringify!($name), Scope::$scope, ReadPhase::Conditional);)*
        }}

        pub(super) fn input(name: &str) -> Option<Input> {
            match name {
                $(stringify!($name) => Some(Input::$binding(&$name)),)*
                _ => None,
            }
        }

        pub(super) fn observe(config: &StartupConfig, reads: &Sources, recorder: &mut Recorder) {
            match config {
                StartupConfig::Execution(config) => {
                    $(resolve(&$name, config.as_ref(), $execution, reads, recorder);)*
                }
                StartupConfig::BackendFree(config) => {
                    $(resolve(&$name, config.as_ref(), $backend_free, reads, recorder);)*
                }
            }
        }
    };
}

fn resolve<T, C>(
    setting: &'static Setting<T>,
    config: &C,
    project: impl FnOnce(&C) -> Option<T>,
    reads: &Sources,
    recorder: &mut Recorder,
) where
    T: cma_effective_config::PublicProjection,
{
    if let (Some(source), Some(value)) = (reads.origin(setting), project(config)) {
        recorder.resolve(setting, value, source);
    } else {
        recorder.mark(setting, State::NotApplicable(Reason::ConditionDisabled));
    }
}

declare_scalars! {
    CHRONO_ACCOUNT_ERASURE_TRANSACTION_DRAIN_SECONDS: Duration = duration / Duration, Execution, |c: &Config| Some(Duration::from_secs(c.account_erasure_transaction_drain_seconds)), |_| None;
    CHRONO_ACTIVITY_RETENTION_DAYS: Duration = duration / Duration, Serve, |c: &Config| Some(c.activity_retention), |c: &BackendFreeConfig| Some(c.activity_retention);
    CHRONO_AGENT_CONTROL_BURST: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.control_admission.burst as u64), |_| None;
    CHRONO_AGENT_CONTROL_DELETE_CREDITS: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.control_admission.delete_credits as u64), |_| None;
    CHRONO_AGENT_CONTROL_DELETE_PER_MINUTE: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.control_admission.delete_per_minute as u64), |_| None;
    CHRONO_AGENT_CONTROL_MAX_CALLERS: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.control_admission.max_callers as u64), |_| None;
    CHRONO_AGENT_CONTROL_OTHER_CREDITS: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.control_admission.other_credits as u64), |_| None;
    CHRONO_AGENT_CONTROL_SPARE_CREDITS: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.control_admission.spare_credits as u64), |_| None;
    CHRONO_AGENT_CONTROL_STOP_CREDITS: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.control_admission.stop_credits as u64), |_| None;
    CHRONO_AGENT_CONTROL_STOP_PER_MINUTE: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.control_admission.stop_per_minute as u64), |_| None;
    CHRONO_AGENT_EVENT_STREAM_FALLBACK_POLL_MS: Duration = duration / Duration, Execution, |c: &Config| Some(c.features.agent_event_stream_fallback), |_| None;
    CHRONO_AGENT_LOG_FLEET_PERCENT: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.agent_log_fleet_percent.into()), |_| None;
    CHRONO_AGENT_MANAGER_MAX_OWNED_AGENTS: u64 = unsigned / Unsigned, Execution, |c: &Config| c.agent_manager_replicas.as_ref().map(|r| u64::from(r.max_owned_agents)), |_| None;
    CHRONO_AGENT_MANAGER_RELAY_CONTROL_RESERVE: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.relay_capacity.control_reserve as u64), |_| None;
    CHRONO_AGENT_MANAGER_RELAY_STREAM_LIMIT: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.relay_capacity.limit as u64), |_| None;
    CHRONO_AGENT_MANAGER_SANDBOX_CPU: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.agent_manager_sandbox_capacity.cpu_millis.into()), |_| None;
    CHRONO_AGENT_MANAGER_SANDBOX_MEMORY: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.agent_manager_sandbox_capacity.memory_mib.into()), |_| None;
    CHRONO_AGENT_OUTPUT_QUIET_COALESCE_MAX_FRAMES: u64 = unsigned / Unsigned, Execution, |c: &Config| c.features.quiet_output.map(|p| p.max_frames() as u64), |_| None;
    CHRONO_AGENT_OUTPUT_QUIET_COALESCE_MAX_MS: Duration = duration / Duration, Execution, |c: &Config| c.features.quiet_output.map(|p| p.max_age()), |_| None;
    CHRONO_AGENT_SANDBOX_HOME_CAPACITY_GIB: u64 = unsigned / Unsigned, Execution, |c: &Config| c.runtime.agent_sandbox_home_policy.as_ref().map(|p| u64::from(p.capacity_gib)), |_| None;
    CHRONO_CLONE_DEPTH: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.execution.clone_depth.into()), |_| None;
    CHRONO_HOME_BACKUP_INTERVAL_SECONDS: Duration = duration / Duration, Execution, |c: &Config| Some(Duration::from_secs(c.home_backup.interval_seconds)), |_| None;
    CHRONO_HOME_BACKUP_MAX_IN_FLIGHT: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.home_backup.max_in_flight.into()), |_| None;
    CHRONO_HTTP_CONNECTION_MAX_AGE_SECONDS: Option<Duration> = optional_duration / OptionalDuration, Execution, |c: &Config| Some(c.http_connection_max_age), |_| None;
    CHRONO_INSTALL_COMMAND_TIMEOUT_SECONDS: Duration = duration / Duration, Execution, |c: &Config| Some(Duration::from_secs(c.execution.command_timeout_seconds)), |_| None;
    CHRONO_INSTALL_TOTAL_TIMEOUT_SECONDS: Duration = duration / Duration, Execution, |c: &Config| Some(Duration::from_secs(c.execution.total_timeout_seconds)), |_| None;
    CHRONO_NATIVE_MACHINE_PREPARED_TARGET: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.runtime.native_machine_prepared_target.into()), |_| None;
    CHRONO_NATIVE_MACHINE_WARM_POOL_TARGET: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.runtime.native_machine_warm_pool_target.into()), |_| None;
    CHRONO_NATIVE_POOL_PREWARM_GENERATION: Option<u64> = optional_unsigned / OptionalUnsigned, Execution, |c: &Config| Some(c.runtime.pool_rollout.fixed_prewarm_generation.map(|generation| generation as u64)), |_| None;
    CHRONO_NATIVE_PREPARED_TARGET: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.runtime.native_prepared_target.into()), |_| None;
    CHRONO_NATIVE_WARM_POOL_TARGET: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.runtime.native_warm_pool_target.into()), |_| None;
    CHRONO_PUBLIC_OWNER_SANDBOX_LIMIT: Option<u64> = optional_unsigned / OptionalUnsigned, Execution, |c: &Config| Some(c.public_owner_sandbox_limit.map(|value| u64::from(value.get()))), |_| None;
    CHRONO_PUBLIC_STREAM_LIMIT: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.public_stream_limit as u64), |_| None;
    CHRONO_RUNTIME_NATIVE_HTTP_SESSION_RESERVE: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.runtime.capacity.native_http_session_reserve as u64), |_| None;
    CHRONO_RUNTIME_REQUEST_LIMIT: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.runtime.capacity.request_limit as u64), |_| None;
    CHRONO_RUNTIME_REQUEST_QUEUE_LIMIT: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.runtime.capacity.request_queue_limit as u64), |_| None;
    CHRONO_RUNTIME_REQUEST_QUEUE_MAX_WAIT_MS: Duration = duration / Duration, Execution, |c: &Config| Some(c.runtime.capacity.request_queue_max_wait), |_| None;
    CHRONO_RUNTIME_REQUEST_RESERVE: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.runtime.capacity.request_reserve as u64), |_| None;
    CHRONO_RUNTIME_STREAM_LIMIT: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.runtime.capacity.stream_limit as u64), |_| None;
    CHRONO_RUNTIME_STREAM_RESERVE: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.runtime.capacity.stream_reserve as u64), |_| None;
    CHRONO_SANDBOX_CPU: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.default_profiles.cpu_millis.into()), |_| None;
    CHRONO_SANDBOX_CREATION_OUTCOME_FIRST_UTC_DAY: u64 = unsigned / Unsigned, Execution, |c: &Config| c.creation_outcomes.as_ref().map(|o| o.first_day as u64), |_| None;
    CHRONO_SANDBOX_GLOBAL_LIMIT: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.global_sandbox_limit.into()), |_| None;
    CHRONO_SANDBOX_HOME_CAPACITY_GIB: u64 = unsigned / Unsigned, Execution, |c: &Config| c.runtime.home_policy.as_ref().map(|p| u64::from(p.capacity_gib)), |_| None;
    CHRONO_SANDBOX_MEMORY: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.default_profiles.memory_mib.into()), |_| None;
    CHRONO_SERVER_RATE_ADMISSION_PER_MINUTE: u64 = unsigned / Unsigned, Serve, |c: &Config| Some(c.rate_limits.admission_per_minute.get().into()), |c: &BackendFreeConfig| Some(c.rate_limits.admission_per_minute.get().into());
    CHRONO_SERVER_RATE_ANONYMOUS_PUBLIC_CONCURRENCY: u64 = unsigned / Unsigned, Serve, |c: &Config| Some(c.rate_limits.anonymous_public.concurrency.get().into()), |c: &BackendFreeConfig| Some(c.rate_limits.anonymous_public.concurrency.get().into());
    CHRONO_SERVER_RATE_ANONYMOUS_PUBLIC_PER_MINUTE: u64 = unsigned / Unsigned, Serve, |c: &Config| Some(c.rate_limits.anonymous_public.per_minute.get().into()), |c: &BackendFreeConfig| Some(c.rate_limits.anonymous_public.per_minute.get().into());
    CHRONO_SERVER_RATE_CONTROL_PER_MINUTE: u64 = unsigned / Unsigned, Serve, |c: &Config| Some(c.rate_limits.control_per_minute.get().into()), |c: &BackendFreeConfig| Some(c.rate_limits.control_per_minute.get().into());
    CHRONO_SERVER_RATE_CREATE_PER_MINUTE: u64 = unsigned / Unsigned, Serve, |c: &Config| Some(c.rate_limits.create_per_minute.get().into()), |c: &BackendFreeConfig| Some(c.rate_limits.create_per_minute.get().into());
    CHRONO_SERVER_RATE_DEFAULT_PER_MINUTE: u64 = unsigned / Unsigned, Serve, |c: &Config| Some(c.rate_limits.default_per_minute.get().into()), |c: &BackendFreeConfig| Some(c.rate_limits.default_per_minute.get().into());
    CHRONO_SERVER_RATE_HEALTH_PER_MINUTE: u64 = unsigned / Unsigned, Serve, |c: &Config| Some(c.rate_limits.health_per_minute.get().into()), |c: &BackendFreeConfig| Some(c.rate_limits.health_per_minute.get().into());
    CHRONO_SERVER_RATE_INPUT_PER_MINUTE: u64 = unsigned / Unsigned, Serve, |c: &Config| Some(c.rate_limits.input_per_minute.get().into()), |c: &BackendFreeConfig| Some(c.rate_limits.input_per_minute.get().into());
    CHRONO_SERVER_TRUSTED_PROXY_HOPS: u64 = unsigned / Unsigned, Serve, |c: &Config| Some(c.trusted_proxies.forwarded_hops as u64), |c: &BackendFreeConfig| Some(c.trusted_proxies.forwarded_hops as u64);
    CHRONO_USAGE_METRICS_GLOBAL_MIB: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.usage_metrics.budgets.global_bytes as u64 / (1024 * 1024)), |_| None;
    CHRONO_USAGE_METRICS_QUEUE: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.usage_metrics.budgets.queue), |_| None;
    CHRONO_USAGE_METRICS_REPORT_MIB: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.usage_metrics.budgets.report_bytes as u64 / (1024 * 1024)), |_| None;
    CHRONO_USAGE_METRICS_REPORT_SECONDS: Duration = duration / Duration, Execution, |c: &Config| Some(Duration::from_secs(c.usage_metrics.budgets.report_seconds)), |_| None;
    CHRONO_USAGE_METRICS_SOURCE_CALLS: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.usage_metrics.budgets.source_calls.into()), |_| None;
    CHRONO_USAGE_METRICS_SOURCE_SECONDS: Duration = duration / Duration, Execution, |c: &Config| Some(Duration::from_secs(c.usage_metrics.budgets.source_seconds)), |_| None;
    CHRONO_USAGE_METRICS_TENANT_MIB: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.usage_metrics.budgets.tenant_bytes as u64 / (1024 * 1024)), |_| None;
    CHRONO_USAGE_METRICS_WORKERS: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.usage_metrics.budgets.workers.into()), |_| None;
    CHRONO_USAGE_REPORTING_MONGO_MAX_POOL_SIZE: u64 = unsigned / Unsigned, Execution, |c: &Config| Some(c.usage_metrics.reporting_pool_size.into()), |_| None;
    CHRONO_USAGE_REPORT_FRESH_SECONDS: Duration = duration / Duration, Execution, |c: &Config| Some(Duration::from_secs(c.usage_metrics.views.freshness_seconds)), |_| None;
    CHRONO_USAGE_REPORT_RETAIN_SECONDS: Duration = duration / Duration, Execution, |c: &Config| Some(Duration::from_secs(c.usage_metrics.views.retain_seconds)), |_| None;
    CHRONO_USAGE_REPORT_WARM_SECONDS: Duration = duration / Duration, Execution, |c: &Config| Some(Duration::from_secs(c.usage_metrics.views.warm_seconds)), |_| None;
}

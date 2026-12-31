use cma_runtime_wire::runtime_failure::capacity::{
    RuntimeCapacityKind, RuntimeCapacityReason, RuntimeWorkloadClass,
};
use cma_sandbox_adapter::{
    capacity_config_rules::{
        configuration_fault, default_request_reserve, required_ready_count, session_reserve,
        unpooled_request_reserve, usable_capacity, CapacityBounds, CapacityConfigurationError,
    },
    capacity_model::{effective_workload_class, native_http_refusal},
};
use vstd::prelude::*;

verus! {

pub fn capacity_configuration_checks_limits_before_reserves() {
    let bounds = CapacityBounds {
        stream_limit: 0, stream_reserve: 0,
        request_limit: 0, request_reserve: 0,
        session_limit: 16, session_reserve: 0,
        queue_limit: 0, queue_wait_ns: 1_000_000,
    };
    let result = configuration_fault(bounds);
    assert(result == Some(CapacityConfigurationError::StreamLimit)); // checks configuration_fault_rule with native_capacity_model::capacity_configuration_checks_limits_before_reserves in capacity_configuration_keeps_first_error_and_limits
}

pub fn capacity_reservations_have_exact_boundaries() {
    let blocked = usable_capacity(4, 4);
    assert(blocked == 0); // checks usable_capacity_rule with native_capacity_model::capacity_reservations_have_exact_boundaries in capacity_headroom_keeps_one_ordinary_slot
    let session = session_reserve(usize::MAX);
    assert(session == 15); // checks session_reserve_rule with native_capacity_model::capacity_reservations_have_exact_boundaries in capacity_headroom_keeps_one_ordinary_slot
    let default = default_request_reserve(32);
    assert(default == 8); // checks default_request_reserve_rule with native_capacity_model::capacity_reservations_have_exact_boundaries in capacity_headroom_keeps_one_ordinary_slot
    let explicit = unpooled_request_reserve(3, 99);
    assert(explicit == 2); // checks unpooled_request_reserve_rule with native_capacity_model::capacity_reservations_have_exact_boundaries in capacity_headroom_keeps_one_ordinary_slot
}

pub fn capacity_fleet_count_covers_both_demands() {
    let count = required_ready_count(3, 50);
    assert(count == Some(51)); // checks required_ready_count_rule with native_capacity_model::capacity_fleet_count_covers_both_demands in capacity_fleet_count_keeps_one_spare
    let overflow = required_ready_count(usize::MAX, 0);
    assert(overflow.is_none());
}

pub fn capacity_only_ordinary_inherits_the_task_scope() {
    use RuntimeWorkloadClass::*;
    let inherited = effective_workload_class(Ordinary, Some(Continuity));
    assert(inherited == Continuity); // checks effective_workload_rule with native_capacity_model::capacity_only_ordinary_inherits_the_task_scope in capacity_task_scope_inherits_only_into_ordinary_calls
    let explicit = effective_workload_class(Control, Some(Continuity));
    assert(explicit == Control);
}

pub fn capacity_http_refusal_has_fixed_labels() {
    let failure = native_http_refusal(RuntimeWorkloadClass::Continuity);
    assert(failure.kind == RuntimeCapacityKind::Request); // checks native_http_capacity_rule with native_capacity_model::capacity_http_refusal_has_fixed_labels in capacity_http_refusal_preserves_original_workload
    assert(failure.class == RuntimeWorkloadClass::Continuity);
    assert(failure.reason == RuntimeCapacityReason::NativeHttpSessions);
}

}

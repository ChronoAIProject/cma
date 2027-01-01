use cma_sandbox_adapter::{hosted_native_http_lane::NativeHttpLane, hosted_native_http_telemetry_policy::*};
use vstd::prelude::*;

verus! {

pub fn lane_reuse() {
    let shared = NativeHttpLane::Control.can_borrow_idle_connection_from(NativeHttpLane::Status, true);
    let renewing = NativeHttpLane::Control.can_borrow_idle_connection_from(NativeHttpLane::Ownership, true);
    let idle = NativeHttpLane::Control.can_borrow_idle_connection_from(NativeHttpLane::Ownership, false);
    let close = NativeHttpLane::CloseAgent.can_borrow_idle_connection_from(NativeHttpLane::Control, false);
    assert(shared && !renewing && idle && !close); // checks native_idle_borrow_rule with native_http_telemetry::lane_reuse in native_http_telemetry::all_lanes_preserve_original_borrow_rules
}

pub fn exact_pool_role() {
    let native = pool_metric_role(true);
    let provider = pool_metric_role(false);
    assert(native@ == "native"@ && provider@ == "retained_provider"@); // checks native_pool_role_rule with native_http_telemetry::exact_pool_role in native_http_telemetry::pool_reports_real_counts_outcome_and_cancellation
}

pub fn checkout_completion() {
    let fresh = checkout_outcome(Some(Outcome::Fresh));
    let cancelled = checkout_outcome(None);
    assert(fresh == Outcome::Fresh && cancelled == Outcome::Cancelled); // checks native_checkout_outcome_rule with native_http_telemetry::checkout_completion in native_http_telemetry::pool_reports_real_counts_outcome_and_cancellation
}

pub fn exact_gauge_label() {
    let slots = Gauge::Slots.label();
    let waiting = Gauge::Waiting.label();
    assert(slots@ == "slots"@ && waiting@ == "waiting"@); // checks native_http_gauge_label_rule with native_http_telemetry::exact_gauge_label in native_http_telemetry::pool_reports_real_counts_outcome_and_cancellation
}

pub fn exact_outcome_label() {
    let reused = Outcome::Reused.label();
    let cancelled = Outcome::Cancelled.label();
    assert(reused@ == "reused"@ && cancelled@ == "cancelled"@); // checks native_http_outcome_label_rule with native_http_telemetry::exact_outcome_label in native_http_telemetry::pool_reports_real_counts_outcome_and_cancellation
}

}

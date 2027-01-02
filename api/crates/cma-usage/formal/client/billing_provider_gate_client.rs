use cma_usage::billing_provider_gate::*;
use vstd::prelude::*;

verus! {

pub fn billing_checks_the_retained_target_and_owner_before_the_empty_shortcut() {
    proof {
        reveal_strlit("provider/current");
        reveal_strlit("provider/previous");
        reveal_strlit("owner");
        reveal_strlit("other");
    }
    let version = billing_batch_plan(2, "provider/current", "provider/current", "owner", "other", 0);
    let target = billing_batch_plan(1, "provider/previous", "provider/current", "owner", "other", 0);
    let owner = billing_batch_plan(1, "provider/current", "provider/current", "owner", "other", 0);
    let empty = billing_batch_plan(1, "provider/current", "provider/current", "owner", "owner", 0);
    let admit = billing_batch_plan(1, "provider/current", "provider/current", "owner", "owner", 1);
    assert(matches!(version, BatchPlan::TargetChanged) && matches!(target, BatchPlan::TargetChanged) // checks billing_batch_plan_rule as billing_batch_plan with billing_provider_gate_client::billing_checks_the_retained_target_and_owner_before_the_empty_shortcut in billing_exporter_boundary::billing_provider_inputs_preserve_identity_order_and_limits
        && matches!(owner, BatchPlan::OwnerMismatch) && matches!(empty, BatchPlan::NoEvents)
        && matches!(admit, BatchPlan::VerifyProvider));
}

pub fn a_subscription_must_match_the_original_owner_plan_and_calendar() {
    proof { reveal_strlit("active"); reveal_strlit("calendar"); reveal_strlit("anniversary"); }
    let valid = Subscription {
        id: Some("id"), owner: Some("owner"), plan: Some("plan"),
        status: Some("active"), timing: Some("calendar"),
    };
    let wrong = Subscription {
        id: Some("id"), owner: Some("owner"), plan: Some("plan"),
        status: Some("active"), timing: Some("anniversary"),
    };
    let admitted = billing_subscription(&valid, "id", "owner", "plan");
    let rejected = billing_subscription(&wrong, "id", "owner", "plan");
    assert(admitted && !rejected); // checks billing_subscription_rule as billing_subscription with billing_provider_gate_client::a_subscription_must_match_the_original_owner_plan_and_calendar in billing_exporter_boundary::billing_provider_inputs_preserve_identity_order_and_limits
}

pub fn the_same_customer_can_only_use_the_actual_utc_aliases() {
    proof { reveal_strlit("UTC"); reveal_strlit("Etc/UTC"); reveal_strlit("Etc/GMT"); }
    let utc = billing_customer(Some("owner"), Some("UTC"), "owner");
    let alternate = billing_customer(Some("owner"), Some("Etc/UTC"), "owner");
    let gmt = billing_customer(Some("owner"), Some("Etc/GMT"), "owner");
    let absent = billing_customer(None, Some("UTC"), "owner");
    assert(utc && alternate && !gmt && !absent); // checks billing_customer_rule as billing_customer with billing_provider_gate_client::the_same_customer_can_only_use_the_actual_utc_aliases in billing_exporter_boundary::billing_provider_inputs_preserve_identity_order_and_limits
}

pub fn quantity_is_required_even_when_the_metric_and_sum_match() {
    proof { reveal_strlit("quantity"); reveal_strlit("count"); }
    let valid = billing_metric_definition(Some("metric"), Some("sum_agg"), Some("quantity"), "metric");
    let invalid = billing_metric_definition(Some("metric"), Some("sum_agg"), Some("count"), "metric");
    assert(valid && !invalid); // checks billing_metric_definition_rule as billing_metric_definition with billing_provider_gate_client::quantity_is_required_even_when_the_metric_and_sum_match in billing_exporter_boundary::billing_provider_inputs_preserve_identity_order_and_limits
}

pub fn the_second_charge_can_supply_the_requested_standard_metric() {
    proof { reveal_strlit("standard"); reveal_strlit("graduated"); reveal_strlit("wanted"); reveal_strlit("other"); }
    let mut first = Vec::new();
    first.push(PlanCharge {
        nested_code: Some("wanted"), direct_code: None, model: Some("graduated"),
    });
    let first_slice = first.as_slice();
    assert forall |i: int| 0 <= i < first_slice@.len() implies
        !#[trigger] charge_matches(&first_slice@[i], "wanted") by { assert(i == 0); }
    let empty_match = billing_standard_charge(first_slice, "wanted");
    first.push(PlanCharge {
        nested_code: Some("other"), direct_code: Some("wanted"), model: Some("standard"),
    });
    let full_slice = first.as_slice();
    assert(charge_matches(&full_slice@[1], "wanted"));
    assert(exists |i: int| 0 <= i < full_slice@.len()
        && #[trigger] charge_matches(&full_slice@[i], "wanted"));
    let full_match = billing_standard_charge(full_slice, "wanted");
    assert(!empty_match && full_match); // checks billing_standard_charge_rule as billing_standard_charge with billing_provider_gate_client::the_second_charge_can_supply_the_requested_standard_metric in billing_exporter_boundary::billing_provider_inputs_preserve_identity_order_and_limits
}

pub fn the_provider_reply_distinguishes_acceptance_refusal_and_unknown() {
    let success = billing_post_reply(299);
    let refused = billing_post_reply(300);
    let lost = billing_post_reply(500);
    let not_server = billing_post_reply(600);
    assert(matches!(success, PostReply::Acknowledged) && matches!(refused, PostReply::Rejected) // checks billing_post_reply_rule as billing_post_reply with billing_provider_gate_client::the_provider_reply_distinguishes_acceptance_refusal_and_unknown in billing_exporter_boundary::billing_provider_inputs_preserve_identity_order_and_limits
        && matches!(lost, PostReply::OutcomeUnknown) && matches!(not_server, PostReply::Rejected));
}

pub fn the_reply_limit_includes_only_the_exact_mebibyte() {
    let exact = billing_reply_bytes(1048575, 1);
    let over = billing_reply_bytes(1048575, 2);
    let overflow = billing_reply_bytes(usize::MAX, 1);
    assert(exact && !over && !overflow); // checks billing_reply_bytes_rule as billing_reply_bytes with billing_provider_gate_client::the_reply_limit_includes_only_the_exact_mebibyte in billing_exporter_boundary::billing_provider_inputs_preserve_identity_order_and_limits
}

pub fn the_claim_preserves_the_actual_delivery_and_driver_error() {
    let accepted = billing_claim::<u64, u64>(Ok(Some(11)));
    let failed = billing_claim::<u64, u64>(Err(12));
    let empty = billing_claim::<u64, u64>(Ok(None));
    assert(matches!(accepted, BillingClaim::Deliver(11)) // checks billing_claim_rule as billing_claim with billing_provider_gate_client::the_claim_preserves_the_actual_delivery_and_driver_error in billing_exporter_boundary::billing_provider_inputs_preserve_identity_order_and_limits
        && matches!(failed, BillingClaim::ReportError(12)) && matches!(empty, BillingClaim::Empty));
}

pub fn invalid_retained_billing_payload_cannot_be_recreated() {
    let retained = billing_frozen_batch::<u64, u64>(Some(Ok(13)));
    let invalid = billing_frozen_batch::<u64, u64>(Some(Err(14)));
    let absent = billing_frozen_batch::<u64, u64>(None);
    assert(matches!(retained, FrozenBillingPlan::Reuse(13)) // checks billing_frozen_batch_rule as billing_frozen_batch with billing_provider_gate_client::invalid_retained_billing_payload_cannot_be_recreated in billing_exporter_boundary::billing_provider_inputs_preserve_identity_order_and_limits
        && matches!(invalid, FrozenBillingPlan::Invalid) && matches!(absent, FrozenBillingPlan::Freeze));
}

pub fn raw_and_legacy_workers_keep_separate_startup_switches() {
    let raw_only = billing_worker_schedule(false, true, false);
    let legacy_only = billing_worker_schedule(true, false, true);
    assert(raw_only@[0] == None && raw_only@[1] == Some(UsageWorker::Meter) // checks billing_worker_schedule_rule as billing_worker_schedule with billing_provider_gate_client::raw_and_legacy_workers_keep_separate_startup_switches in billing_exporter_boundary::billing_provider_inputs_preserve_identity_order_and_limits
        && raw_only@[2] == Some(UsageWorker::RawExport) && raw_only@[3] == None
        && legacy_only@[0] == Some(UsageWorker::Projection) && legacy_only@[1] == Some(UsageWorker::Meter)
        && legacy_only@[2] == None && legacy_only@[3] == Some(UsageWorker::BillingExport));
}

}

use cma_sandbox_ops::outbox_pool_claim_diagnostic_rules::*;
use cma_types::OutboxStatus;
use vstd::prelude::*;

verus! {

pub fn check_diagnostic_guard_query_rule() {
    let empty = diagnostic_guard_query(0);
    assert(!empty); // checks diagnostic_guard_query_rule with outbox_pool_claim_diagnostic_client::check_diagnostic_guard_query_rule in outbox_pool_claim_diagnostic::diagnostic_reads_exact_pool_and_skips_empty_guard_query
    let nonempty = diagnostic_guard_query(1);
    assert(nonempty);
}

pub fn check_diagnostic_fence_rule() {
    let negative = diagnostic_fence(-1);
    assert(negative is None);
    let zero = diagnostic_fence(0);
    assert(zero == Some(0)); // checks diagnostic_fence_rule with outbox_pool_claim_diagnostic_client::check_diagnostic_fence_rule in outbox_pool_claim_diagnostic::diagnostic_reads_exact_pool_and_skips_empty_guard_query
    let ceiling = diagnostic_fence(i64::MAX);
    assert(ceiling == Some(9223372036854775807u64));
}

pub fn check_diagnostic_guard_route_rule() {
    let foreign = diagnostic_guard_route("lease-a", Some(Some(("lease-b", 12u8))));
    assert(foreign matches DiagnosticGuardRoute::Refused(label) && label@ == "guard_mismatch"@); // checks diagnostic_guard_route_rule with outbox_pool_claim_diagnostic_client::check_diagnostic_guard_route_rule in outbox_pool_claim_diagnostic::diagnostic_reads_exact_pool_and_skips_empty_guard_query
    let absent = diagnostic_guard_route::<u8>("lease-a", None);
    assert(absent matches DiagnosticGuardRoute::Refused(label) && label@ == "guard_missing"@);
    let malformed = diagnostic_guard_route::<u8>("lease-a", Some(None));
    assert(malformed matches DiagnosticGuardRoute::Refused(label) && label@ == "guard_mismatch"@);
    let original = diagnostic_guard_route("lease-a", Some(Some(("lease-a", 41u8))));
    assert(original matches DiagnosticGuardRoute::Describe(value) && value == 41);
}

pub fn check_diagnostic_origin_label_rule() {
    let unreadable = diagnostic_origin_label(None);
    assert(unreadable@ == "unknown"@); // checks diagnostic_origin_label_rule with outbox_pool_claim_diagnostic_client::check_diagnostic_origin_label_rule in outbox_pool_claim_diagnostic::diagnostic_reads_exact_pool_and_skips_empty_guard_query
    let prepared = diagnostic_origin_label(Some(true));
    assert(prepared@ == "prepared_refill"@);
    let ordinary = diagnostic_origin_label(Some(false));
    assert(ordinary@ == "provision_sandbox"@);
}

pub fn check_diagnostic_status_label_rule() {
    let unreadable = diagnostic_status_label(None);
    assert(unreadable@ == "unknown"@); // checks diagnostic_status_label_rule with outbox_pool_claim_diagnostic_client::check_diagnostic_status_label_rule in outbox_pool_claim_diagnostic::diagnostic_reads_exact_pool_and_skips_empty_guard_query
    let pending = diagnostic_status_label(Some(OutboxStatus::Pending));
    assert(pending@ == "pending"@);
    let dead = diagnostic_status_label(Some(OutboxStatus::DeadLetter));
    assert(dead@ == "dead_letter"@);
}

}

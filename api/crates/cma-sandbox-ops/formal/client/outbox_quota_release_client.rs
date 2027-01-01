use cma_sandbox_ops::outbox_quota_release_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_quota_release_flag_rule() {
    let released = quota_release_flag(Ok(Some(true)));
    assert(released is Released); // checks quota_release_flag_rule with outbox_quota_release_client::check_quota_release_flag_rule in outbox_quota_release::quota_acknowledgement_preserves_bson_error_order
    let malformed = quota_release_flag(Err(()));
    assert(malformed is Malformed);
}

pub fn check_quota_release_operation_rule() {
    let missing = quota_release_operation(QuotaOperation::Missing);
    assert(missing is None); // checks quota_release_operation_rule with outbox_quota_release_client::check_quota_release_operation_rule in outbox_quota_release::quota_origin_preserves_native_and_historical_lineage
    let historical = quota_release_operation(QuotaOperation::Historical);
    assert(historical == Some(None));
}

pub fn check_quota_release_shape_rule() {
    let short = quota_release_shape(1);
    assert(!short); // checks quota_release_shape_rule with outbox_quota_release_client::check_quota_release_shape_rule in outbox_quota_release::quota_acknowledgement_preserves_bson_error_order
    let exact = quota_release_shape(2);
    assert(exact);
}

pub fn check_quota_positive_fence_rule() {
    let zero = quota_positive_fence(0);
    assert(!zero); // checks quota_positive_fence_rule with outbox_quota_release_client::check_quota_positive_fence_rule in outbox_quota_release::quota_origin_preserves_native_and_historical_lineage
}

pub fn check_quota_native_lineage_rule(original: &str, current: &str)
    requires original@ != current@,
{
    let foreign = quota_native_lineage(original, current, 7, Some(7), 9);
    assert(foreign == Some(false)); // checks quota_native_lineage_rule with outbox_quota_release_client::check_quota_native_lineage_rule in outbox_quota_release::quota_origin_preserves_native_and_historical_lineage
    let prior = quota_native_lineage(original, current, 6, Some(7), 9);
    assert(prior == Some(true));
    let negative = quota_native_lineage(original, current, 6, Some(-1), 9);
    assert(negative is None);
}

pub fn check_quota_historical_fence_rule() {
    let zero = quota_historical_fence(1);
    assert(zero is None); // checks quota_historical_fence_rule with outbox_quota_release_client::check_quota_historical_fence_rule in outbox_quota_release::quota_origin_preserves_native_and_historical_lineage
    let previous = quota_historical_fence(8);
    assert(previous == Some(7u64));
}

pub fn check_quota_historical_lineage_rule() {
    let wrong = quota_historical_lineage(8, 7);
    assert(!wrong); // checks quota_historical_lineage_rule with outbox_quota_release_client::check_quota_historical_lineage_rule in outbox_quota_release::quota_origin_preserves_native_and_historical_lineage
}

pub fn check_quota_historical_source_rule(status: &str) {
    let allowed = quota_historical_source(status);
    assert(allowed == (status@ == "failed"@)); // checks quota_historical_source_rule with outbox_quota_release_client::check_quota_historical_source_rule in outbox_quota_release::quota_origin_preserves_native_and_historical_lineage
}

pub fn check_quota_acknowledgement_rule() {
    let wrong_fence = quota_acknowledgement(QuotaOperation::Historical, None, 8, 7);
    assert(!wrong_fence); // checks quota_acknowledgement_rule with outbox_quota_release_client::check_quota_acknowledgement_rule in outbox_quota_release::quota_acknowledgement_preserves_bson_error_order
    let missing = quota_acknowledgement(QuotaOperation::Missing, None, 7, 7);
    assert(!missing);
}

pub fn check_quota_owner_fence_rule() {
    let invalid = quota_owner_fence(-1);
    assert(!invalid); // checks quota_owner_fence_rule with outbox_quota_release_client::check_quota_owner_fence_rule in outbox_quota_release::quota_offset_keeps_original_session_and_cas_order
    let initial = quota_owner_fence(0);
    assert(initial);
}

pub fn check_quota_updated_once_rule() {
    let many = quota_updated_once(2);
    assert(!many); // checks quota_updated_once_rule with outbox_quota_release_client::check_quota_updated_once_rule in outbox_quota_release::quota_offset_keeps_original_session_and_cas_order
    let one = quota_updated_once(1);
    assert(one);
}

}

use cma_usage::{
    allocation_bucket_lease_rules::*,
    allocation_bucket_schema_plan::Lane,
    sandbox_metrics::MetricsError,
};
use vstd::prelude::*;

verus! {

pub fn claim_refuses_negative_clock_and_floors_server_milliseconds() {
    let negative = claim_clock(-1);
    let exact = claim_clock(1_999);
    let next = claim_clock(2_000);
    assert(negative == Err(MetricsError::Unavailable) && exact == Ok(1) && next == Ok(2)); // checks claim_clock_rule as bucket_lease_claim_clock with allocation_bucket_lease_client::claim_refuses_negative_clock_and_floors_server_milliseconds in allocation_bucket_publication_boundary::claim_clock_and_generation_refuse_invalid_driver_values
}

pub fn generation_preserves_the_positive_stored_value() {
    let missing = claim_generation(None);
    let zero = claim_generation(Some(0));
    let valid = claim_generation(Some(19));
    assert(missing == Err(MetricsError::Unavailable) && zero == Err(MetricsError::Unavailable) // checks claim_generation_rule as bucket_lease_claim_generation with allocation_bucket_lease_client::generation_preserves_the_positive_stored_value in allocation_bucket_publication_boundary::claim_clock_and_generation_refuse_invalid_driver_values
        && valid == Ok(19));
}

pub fn four_rows_fit_and_the_fifth_requires_a_smaller_page() {
    let four = publication_count(4);
    let five = publication_count(5);
    assert(four == Ok(()) && five == Err(MetricsError::Busy)); // checks publication_count_rule as bucket_lease_publication_count with allocation_bucket_lease_client::four_rows_fit_and_the_fifth_requires_a_smaller_page in allocation_bucket_publication_boundary::publication_keeps_inclusive_page_caps_and_exact_lease_count
}

pub fn last_byte_fits_and_the_next_requires_a_smaller_page() {
    let exact = publication_bytes(4_194_304);
    let over = publication_bytes(4_194_305);
    assert(exact == Ok(()) && over == Err(MetricsError::Busy)); // checks publication_bytes_rule as bucket_lease_publication_bytes with allocation_bucket_lease_client::last_byte_fits_and_the_next_requires_a_smaller_page in allocation_bucket_publication_boundary::publication_keeps_inclusive_page_caps_and_exact_lease_count
}

pub fn a_control_update_requires_one_match() {
    let miss = publication_fence(0);
    let one = publication_fence(1);
    let multiple = publication_fence(2);
    assert(miss == Err(MetricsError::Unavailable) && one == Ok(()) // checks publication_fence_rule as bucket_lease_publication_fence with allocation_bucket_lease_client::a_control_update_requires_one_match in allocation_bucket_publication_boundary::publication_keeps_inclusive_page_caps_and_exact_lease_count
        && multiple == Err(MetricsError::Unavailable));
}

pub fn a_finished_pass_waits_a_minute_and_pending_work_waits_one_second() {
    let complete = publication_delay(true);
    let pending = publication_delay(false);
    assert(complete == 60_000 && pending == 1_000); // checks publication_delay_rule as bucket_lease_publication_delay with allocation_bucket_lease_client::a_finished_pass_waits_a_minute_and_pending_work_waits_one_second in allocation_bucket_publication_boundary::progress_wire_preserves_fields_and_exact_wake_times
}

pub fn only_an_observed_commit_succeeds() {
    let committed = publication_commit_result(PublicationCommit::Committed);
    let retry = publication_commit_result(PublicationCommit::Retry);
    let unknown = publication_commit_result(PublicationCommit::Unknown);
    let failed = publication_commit_result(PublicationCommit::Failed);
    assert(committed == Ok(()) && retry == Err(MetricsError::Unavailable) // checks publication_commit_rule as bucket_lease_publication_commit_result with allocation_bucket_lease_client::only_an_observed_commit_succeeds in allocation_bucket_publication_boundary::unknown_commit_and_active_erasure_keep_publication_unavailable
        && unknown == Err(MetricsError::Unavailable) && failed == Err(MetricsError::Unavailable));
}

pub fn newer_retained_value_and_read_error_stop_replacement() {
    let absent = publication_replace(None);
    let keep = publication_replace(Some(Ok(false)));
    let error = publication_replace(Some(Err(MetricsError::Unavailable)));
    assert(absent == Ok(true) && keep == Ok(false) && error == Err(MetricsError::Unavailable)); // checks publication_replace_rule as bucket_lease_publication_replace with allocation_bucket_lease_client::newer_retained_value_and_read_error_stop_replacement in allocation_bucket_publication_boundary::unknown_commit_and_active_erasure_keep_publication_unavailable
}

pub fn an_existing_lease_uses_the_exact_identity_and_strict_time() {
    let fence = publication_lease_filter(Lane::Backfill, "prior-holder", 7);
    assert(fence.key@ == "allocation-buckets-v1:backfill"@ && fence.holder@ == "prior-holder"@ // checks publication_lease_filter_rule as bucket_lease_publication_lease_filter with allocation_bucket_lease_client::an_existing_lease_uses_the_exact_identity_and_strict_time in allocation_bucket_publication_boundary::claim_and_fence_bind_the_original_keys_clocks_and_lease_values
        && fence.generation == 7 && fence.comparison@ == "$gt"@
        && fence.lease_until@ == "$lease_until"@ && fence.server_time@ == "$$NOW"@);
}

pub fn a_new_claim_requires_both_clocks_due() {
    let claim = allocation_bucket_claim(Lane::Live);
    assert(claim.key@ == "allocation-buckets-v1:live"@ && claim.schema == 1 // checks allocation_bucket_claim_rule as bucket_lease_allocation_bucket_claim with allocation_bucket_lease_client::a_new_claim_requires_both_clocks_due in allocation_bucket_publication_boundary::claim_and_fence_bind_the_original_keys_clocks_and_lease_values
        && claim.lease_until@ == "$lease_until"@ && claim.next_at@ == "$next_at"@
        && claim.server_time@ == "$$NOW"@ && claim.conjunction@ == "$and"@
        && claim.comparison@ == "$lte"@ && claim.generation_step == 1 && claim.lease_ms == 60_000);
}

pub fn byte_total_counts_the_full_current_document() {
    let total = publication_add_bytes(4_194_303, 2);
    assert(total == 4_194_305); // checks publication_add_bytes_rule as bucket_lease_publication_add_bytes with allocation_bucket_lease_client::byte_total_counts_the_full_current_document in allocation_bucket_publication_boundary::publication_keeps_inclusive_page_caps_and_exact_lease_count
}

pub fn deletion_lookup_preserves_three_existing_observations() {
    let query = allocation_bucket_erasure("bucket-owner");
    assert(query.owner@ == "bucket-owner"@ && query.active_field@ == "active_subject_hash"@ // checks allocation_bucket_erasure_rule as bucket_lease_allocation_bucket_erasure with allocation_bucket_lease_client::deletion_lookup_preserves_three_existing_observations in allocation_bucket_publication_boundary::unknown_commit_and_active_erasure_keep_publication_unavailable
        && query.status_field@ == "status"@ && query.complete_status@ == "completed"@
        && query.array_type@ == "array"@ && query.disjunction@ == "$or"@
        && query.exists_operator@ == "$exists"@ && query.exists
        && query.inequality_operator@ == "$ne"@ && query.type_operator@ == "$type"@);
}

pub fn erasure_excludes_replacement_for_that_owner() {
    let active = publication_owner_allowed(true);
    let absent = publication_owner_allowed(false);
    assert(!active && absent); // checks publication_owner_rule as bucket_lease_publication_owner_allowed with allocation_bucket_lease_client::erasure_excludes_replacement_for_that_owner in allocation_bucket_publication_boundary::unknown_commit_and_active_erasure_keep_publication_unavailable
}

}

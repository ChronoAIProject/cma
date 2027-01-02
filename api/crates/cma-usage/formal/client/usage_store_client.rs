use cma_kit_mongo::transactions::CommitResolution;
use cma_usage::usage_store_rules::*;
use vstd::prelude::*;

verus! {

pub fn state_record_builder_preserves_all_original_signed_fields() {
    let plan = usage_state_record_plan("sandbox", "owner", 17, 3);
    assert(plan.id@ == "sandbox"@ && plan.owner@ == "owner"@ && plan.revision == 17 && plan.schema == 3); // checks usage_state_record_plan_rule as usage_state_record_plan with usage_store_client::state_record_builder_preserves_all_original_signed_fields in usage_store_boundary::usage_state_keeps_original_id_owner_and_signed_revision
}

pub fn event_record_builder_keeps_interval_and_initial_delivery_state() {
    let plan = usage_event_record_plan(DecodedEventQuery { key: "key", sandbox: "sandbox", owner: "owner", revision: 7, start: 15, end: 29 }, 3);
    assert(plan.query.key@ == "key"@ && plan.query.sandbox@ == "sandbox"@ && plan.query.owner@ == "owner"@ // checks usage_event_record_plan_rule as usage_event_record_plan with usage_store_client::event_record_builder_keeps_interval_and_initial_delivery_state in usage_store_boundary::usage_event_keeps_signed_half_open_interval_and_scalar_delivery
        && plan.query.revision == 7 && plan.query.start == 15 && plan.query.end == 29 && plan.schema == 3
        && !plan.delivered && plan.retry_at == 0 && plan.lease_until == 0);
}

pub fn ledger_indexes_retain_exact_key_order_and_ascending_direction() {
    let indexes = usage_index_layout();
    assert(indexes.state@[0]@ == "owner"@ && indexes.state@[1]@ == "_id"@ // checks usage_index_layout_rule as usage_index_layout with usage_store_client::ledger_indexes_retain_exact_key_order_and_ascending_direction in usage_store_boundary::usage_index_set_preserves_the_existing_collection_fields_and_order
        && indexes.ledger@[0]@ == "sandbox_id"@ && indexes.ledger@[1]@ == "revision"@
        && indexes.owner@[0]@ == "owner"@ && indexes.owner@[1]@ == "ended_at"@
        && indexes.delivery@[0]@ == "billing_delivered"@ && indexes.delivery@[1]@ == "billing_retry_at"@
        && indexes.delivery@[2]@ == "ended_at"@ && indexes.delivery@[3]@ == "_id"@ && indexes.direction == 1);
}

pub fn grant_decoder_requires_the_actual_service_access_revision() {
    let ordinary = usage_lifecycle_admission(false, UsageEventTag::Other);
    let accepted = usage_lifecycle_admission(true, UsageEventTag::AccessRevision);
    let denied = usage_lifecycle_admission(true, UsageEventTag::Other);
    assert(ordinary matches Some(LifecycleDecoder::Ordinary) // checks usage_lifecycle_admission_rule as usage_lifecycle_admission with usage_store_client::grant_decoder_requires_the_actual_service_access_revision in usage_store_boundary::usage_lifecycle_modes_dispatch_from_the_original_event_and_watermark
        && (accepted matches Some(LifecycleDecoder::AccessGrant)) && denied.is_none());
}

pub fn source_observation_routes_all_four_original_modes() {
    let lifecycle = usage_observation_action(UsageRecordMode::Lifecycle);
    let checkpoint = usage_observation_action(UsageRecordMode::Checkpoint);
    let funded = usage_observation_action(UsageRecordMode::FundedCheckpoint);
    let captured = usage_observation_action(UsageRecordMode::CaptureCheckpoint);
    assert((lifecycle matches UsageObservationAction::Standard { checkpoint: false }) // checks usage_observation_action_rule as usage_observation_action with usage_store_client::source_observation_routes_all_four_original_modes in usage_store_boundary::usage_lifecycle_modes_dispatch_from_the_original_event_and_watermark
        && (checkpoint matches UsageObservationAction::Standard { checkpoint: true })
        && funded is Funded && captured is Capture);
}

pub fn preloaded_absence_is_distinct_from_requesting_a_driver_read() {
    let lookup = usage_prior::<u64>(None);
    let absent = usage_prior::<u64>(Some(None));
    let present = usage_prior(Some(Some(37u64)));
    assert(lookup is Read && (absent matches UsagePrior::Supplied(None)) // checks usage_prior_rule as usage_prior with usage_store_client::preloaded_absence_is_distinct_from_requesting_a_driver_read in usage_store_boundary::usage_batch_preserves_prefetched_absence_and_exact_replacement_fence
        && (present matches UsagePrior::Supplied(Some(37))));
}

pub fn state_insert_and_fenced_replace_bind_the_exact_prior_observation() {
    let insert = usage_state_fence("sbx_a", "owner", None);
    let replace = usage_state_fence("sbx_a", "owner", Some(8));
    assert(insert is Insert && (replace matches UsageStateFence::Replace { id, owner, revision } // checks usage_state_fence_rule as usage_state_fence with usage_store_client::state_insert_and_fenced_replace_bind_the_exact_prior_observation in usage_store_boundary::usage_batch_preserves_prefetched_absence_and_exact_replacement_fence
        && id@ == "sbx_a"@ && owner@ == "owner"@ && revision == 8));
}

pub fn emitted_usage_documents_use_no_insert_one_insert_or_ordered_batch() {
    let empty = usage_batch_write(0);
    let single = usage_batch_write(1);
    let many = usage_batch_write(2);
    assert(empty is None && single is Single && (many matches UsageBatchWrite::Multiple { ordered: true })); // checks usage_batch_write_rule as usage_batch_write with usage_store_client::emitted_usage_documents_use_no_insert_one_insert_or_ordered_batch in usage_store_boundary::usage_batch_preserves_prefetched_absence_and_exact_replacement_fence
}

pub fn custody_only_save_preserves_the_previous_observation() {
    let custody = usage_saved_revision(7, 7);
    let metering = usage_saved_revision(8, 7);
    assert(!custody && metering); // checks usage_saved_revision_rule as usage_saved_revision with usage_store_client::custody_only_save_preserves_the_previous_observation in usage_store_boundary::usage_saved_readback_and_commit_preserve_original_errors_and_retry_order
}

pub fn saved_aggregate_revision_requires_the_actual_matching_bson_integer() {
    let exact = usage_save_expected_revision(Some(8), 8);
    let missing = usage_save_expected_revision(None, 8);
    let wrong = usage_save_expected_revision(Some(7), 8);
    assert(exact && !missing && !wrong); // checks usage_save_expected_revision_rule as usage_save_expected_revision with usage_store_client::saved_aggregate_revision_requires_the_actual_matching_bson_integer in usage_store_boundary::usage_saved_readback_and_commit_preserve_original_errors_and_retry_order
}

pub fn saved_readback_must_match_revision_owner_and_creation_time() {
    let wanted = SavedUsageParent { revision: 8, owner: "owner", created_at: "2026-12-31T12:00:00Z" };
    let same = usage_saved_parent(&wanted, &wanted);
    let other = SavedUsageParent { revision: 8, owner: "owner", created_at: "2026-12-31T12:00:01Z" };
    let newer = SavedUsageParent { revision: 9, owner: "owner", created_at: "2026-12-31T12:00:00Z" };
    let foreign = SavedUsageParent { revision: 8, owner: "foreign", created_at: "2026-12-31T12:00:00Z" };
    let wrong_time = usage_saved_parent(&wanted, &other);
    let wrong_revision = usage_saved_parent(&wanted, &newer);
    let wrong_owner = usage_saved_parent(&wanted, &foreign);
    assert(same && !wrong_time && !wrong_revision && !wrong_owner); // checks usage_saved_parent_rule as usage_saved_parent with usage_store_client::saved_readback_must_match_revision_owner_and_creation_time in usage_store_boundary::usage_saved_readback_and_commit_preserve_original_errors_and_retry_order
}

pub fn only_apply_failures_abort_and_only_retryable_failures_retry() {
    let start = usage_save_disposition(UsageSaveStage::Open, true);
    let retry = usage_save_disposition(UsageSaveStage::Apply, true);
    let failed = usage_save_disposition(UsageSaveStage::Apply, false);
    assert(start.retry && !start.abort && retry.retry && retry.abort && !failed.retry && failed.abort); // checks usage_save_disposition_rule as usage_save_disposition with usage_store_client::only_apply_failures_abort_and_only_retryable_failures_retry in usage_store_boundary::usage_saved_readback_and_commit_preserve_original_errors_and_retry_order
}

pub fn a_commit_with_unknown_outcome_returns_the_original_error() {
    let ok = usage_save_commit::<u8>(CommitResolution::Committed);
    let retry = usage_save_commit(CommitResolution::Retry(1u8));
    let uncertain = usage_save_commit(CommitResolution::Unknown(3u8));
    let failed = usage_save_commit(CommitResolution::Failed(7u8));
    assert(ok is ReturnSuccess && retry is Retry && (uncertain matches UsageCommitAction::ReturnError(3)) // checks usage_save_commit_rule as usage_save_commit with usage_store_client::a_commit_with_unknown_outcome_returns_the_original_error in usage_store_boundary::usage_saved_readback_and_commit_preserve_original_errors_and_retry_order
        && (failed matches UsageCommitAction::ReturnError(7)));
}

pub fn state_query_fields_require_the_actual_owner_and_original_i64_revision() {
    let matched = StateQueryIdentity { id: Some("sandbox"), owner: Some("owner"), revision: Some(7) };
    let other_owner = StateQueryIdentity { id: Some("sandbox"), owner: Some("other"), revision: Some(7) };
    let malformed_revision = StateQueryIdentity { id: Some("sandbox"), owner: Some("owner"), revision: None };
    let good = usage_state_matches(&matched, ("sandbox", "owner", 7));
    let wrong = usage_state_matches(&other_owner, ("sandbox", "owner", 7));
    let malformed = usage_state_matches(&malformed_revision, ("sandbox", "owner", 7));
    assert(good && !wrong && !malformed); // checks usage_state_identity_rule as usage_state_identity with usage_store_client::state_query_fields_require_the_actual_owner_and_original_i64_revision in usage_store_boundary::usage_state_keeps_original_id_owner_and_signed_revision
}

pub fn ledger_event_requires_both_exact_interval_ends() {
    let expected = DecodedEventQuery {
        key: "key", sandbox: "sandbox", owner: "owner", revision: 7, start: 100, end: 110,
    };
    let matched = EventQueryIdentity {
        key: Some("key"), sandbox: Some("sandbox"), owner: Some("owner"), revision: Some(7), start: Some(100), end: Some(110),
    };
    let wrong_end = EventQueryIdentity {
        key: Some("key"), sandbox: Some("sandbox"), owner: Some("owner"), revision: Some(7), start: Some(100), end: Some(111),
    };
    let good = usage_event_matches(&matched, &expected);
    let wrong = usage_event_matches(&wrong_end, &expected);
    assert(good && !wrong); // checks usage_event_identity_rule as usage_event_identity with usage_store_client::ledger_event_requires_both_exact_interval_ends in usage_store_boundary::usage_event_keeps_signed_half_open_interval_and_scalar_delivery
}

pub fn source_pair_compares_the_preceding_sequence_and_actual_revision() {
    let original = usage_expected_source(7, Some(0), 9);
    let first = usage_expected_source(0, None, 9);
    assert(original == (6, 0) && first == (0, 9)); // checks usage_expected_source_rule as usage_expected_source with usage_store_client::source_pair_compares_the_preceding_sequence_and_actual_revision in usage_store_boundary::usage_lifecycle_modes_dispatch_from_the_original_event_and_watermark
}

pub fn either_watermark_difference_requires_rebaseline() {
    let present = usage_needs_rebaseline(Some((7, 9)), (7, 9));
    let missing = usage_needs_rebaseline(None, (7, 9));
    let sequence = usage_needs_rebaseline(Some((6, 9)), (7, 9));
    let revision = usage_needs_rebaseline(Some((7, 8)), (7, 9));
    assert(!present && !missing && sequence && revision); // checks usage_rebaseline_rule as usage_rebaseline with usage_store_client::either_watermark_difference_requires_rebaseline in usage_store_boundary::usage_lifecycle_modes_dispatch_from_the_original_event_and_watermark
}

pub fn ledger_owner_and_creation_time_both_bind_the_original_sandbox() {
    let present = usage_parent_matches(("owner", 7), ("owner", 7));
    let owner = usage_parent_matches(("other", 7), ("owner", 7));
    let time = usage_parent_matches(("owner", 8), ("owner", 7));
    assert(present && !owner && !time); // checks usage_parent_matches_rule as usage_parent_matches with usage_store_client::ledger_owner_and_creation_time_both_bind_the_original_sandbox in usage_store_boundary::usage_lifecycle_modes_dispatch_from_the_original_event_and_watermark
}

pub fn ledger_replacement_requires_one_actual_match() {
    let absent = usage_replace_applied(0);
    let one = usage_replace_applied(1);
    let many = usage_replace_applied(2);
    assert(!absent && one && !many); // checks usage_replace_count_rule as usage_replace_count with usage_store_client::ledger_replacement_requires_one_actual_match in usage_store_boundary::usage_batch_preserves_prefetched_absence_and_exact_replacement_fence
}

pub fn legacy_boolean_selects_the_original_observation_mode() {
    let lifecycle = usage_legacy_mode(false);
    let checkpoint = usage_legacy_mode(true);
    assert(lifecycle is Lifecycle && checkpoint is Checkpoint); // checks usage_legacy_mode_rule as usage_legacy_mode with usage_store_client::legacy_boolean_selects_the_original_observation_mode in usage_store_boundary::usage_lifecycle_modes_dispatch_from_the_original_event_and_watermark
}

}

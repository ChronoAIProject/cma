use cma_ops::measured_capture_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_measured_writer_floor() {
    let supplied = measured_writer_floor::<u64, ()>(Ok(Some(9)));
    let absent = measured_writer_floor::<u64, ()>(Ok(None));
    let unreadable = measured_writer_floor::<u64, ()>(Err(()));
    assert(supplied == Ok(Some(9u64)) && absent == Ok(None) && unreadable == Err(())); // checks measured_writer_floor_rule with measured_capture_client::check_measured_writer_floor in measured_capture_boundary::measured_writer_floor_keeps_absence_distinct_from_unreadable
}

pub fn check_measured_route(arguments: &[String])
    requires arguments@.len() == 2, arguments@[0]@ == "--measured-index-backfill"@ {
    let result = measured_route(arguments);
    assert(result matches MeasuredRoute::Backfill(Some(predecessor)) && predecessor@ == arguments@[1]@); // checks measured_route_rule as measured_route_rule with measured_capture_client::check_measured_route in measured_capture_boundary::measured_dispatch_preserves_envelopes
}

pub fn check_measured_window_input(arguments: &[String])
    requires arguments@.len() == 4, arguments@[0]@ == "--measured-capture"@, measured_target_rule(vstd::utf8::encode_utf8(arguments@[1]@), false, true) {
    let result = measured_window_input(arguments, false);
    assert((&result) matches Some(input) && input.target@ == arguments@[1]@ && input.from@ == arguments@[2]@ && input.to@ == arguments@[3]@); // checks measured_window_input_rule as measured_window_input_rule with measured_capture_client::check_measured_window_input in measured_capture_boundary::measured_dispatch_preserves_envelopes
}

pub fn check_measured_target(target: &str)
    requires vstd::utf8::encode_utf8(target@).len() != 64 {
    let valid = measured_target(target, true);
    assert(!valid); // checks measured_target_rule as measured_target_rule with measured_capture_client::check_measured_target in measured_capture_boundary::measured_dispatch_preserves_envelopes
}

pub fn check_measured_window() {
    let accepted = measured_window(1, 901, 901);
    let too_wide = measured_window(1, 902, 902);
    let future = measured_window(1, 2, 1);
    assert(((&accepted) matches Some(window) && window.from == 1 && window.to == 901) && too_wide is None && future is None); // checks measured_window_rule as measured_window_rule with measured_capture_client::check_measured_window in measured_capture_boundary::measured_dispatch_preserves_envelopes
}

pub fn check_measured_batch_input(arguments: &[String])
    requires arguments@.len() == 3 {
    let input = measured_batch_input(arguments);
    assert((&input) matches Some(input) && input.file@ == arguments@[1]@ && input.destination@ == arguments@[2]@); // checks measured_batch_input_rule as measured_batch_input_rule with measured_capture_client::check_measured_batch_input in measured_capture_boundary::measured_dispatch_preserves_envelopes
}

pub fn check_measured_enabled() {
    let exact = measured_enabled(Some("true"));
    let absent = measured_enabled(None);
    let alternate = measured_enabled(Some("TRUE"));
    assert(exact && !absent && !alternate); // checks measured_enabled_rule as measured_enabled_rule with measured_capture_client::check_measured_enabled in measured_capture_boundary::measured_dispatch_preserves_envelopes
}

pub fn check_measured_deadline() {
    let preview = measured_deadline(MeasuredDeadline::Preview);
    let capture = measured_deadline(MeasuredDeadline::Capture);
    let batch = measured_deadline(MeasuredDeadline::Batch);
    let index = measured_deadline(MeasuredDeadline::Index);
    assert(preview == 30 && capture == 90 && batch == 45 && index == 300); // checks measured_deadline_rule as measured_deadline_rule with measured_capture_client::check_measured_deadline in measured_capture_boundary::measured_dispatch_preserves_envelopes
}

pub fn check_measured_cutoff() {
    let exact = measured_cutoff(1000, 1);
    let past_floor = measured_cutoff(1001, 1);
    let overflow = measured_cutoff(0, u64::MAX);
    assert(exact && !past_floor && !overflow); // checks measured_cutoff_rule as measured_cutoff_rule with measured_capture_client::check_measured_cutoff in measured_capture_boundary::measured_dispatch_preserves_envelopes
}

pub fn check_measured_index_authority() {
    let indexed = measured_index_authority(true, true, false);
    let refused = measured_index_authority(true, false, true);
    let legacy = measured_index_authority(false, true, true);
    let ready = measured_index_authority(false, false, false);
    assert(indexed is RequireSchema && refused is MissingGrant && legacy is CheckLegacyGeneration && ready is Ready); // checks measured_index_authority_rule as measured_index_authority_rule with measured_capture_client::check_measured_index_authority in measured_capture_boundary::measured_authority_cannot_bypass_generation_or_schema
}

pub fn check_measured_legacy_writer() {
    let started = measured_legacy_writer(true);
    let absent = measured_legacy_writer(false);
    assert(!started && absent); // checks measured_legacy_writer_rule as measured_legacy_writer_rule with measured_capture_client::check_measured_legacy_writer in measured_capture_boundary::measured_authority_cannot_bypass_generation_or_schema
}

pub fn check_measured_pending_schema() {
    let migrated = measured_pending_schema(0);
    let pending = measured_pending_schema(1);
    assert(migrated && !pending); // checks measured_pending_schema_rule as measured_pending_schema_rule with measured_capture_client::check_measured_pending_schema in measured_capture_boundary::measured_authority_cannot_bypass_generation_or_schema
}

pub fn check_measured_required_schema() {
    let failed = measured_required_schema(MeasuredSchema::Batch, false);
    assert(failed matches Err(message) && message@ == "measured batch custody requires its explicit schema migration"@); // checks measured_required_schema_rule as measured_required_schema_rule with measured_capture_client::check_measured_required_schema in measured_capture_boundary::measured_authority_cannot_bypass_generation_or_schema
}

pub fn check_measured_operator_authority() {
    let isolated = measured_operator_authority(true);
    let shared = measured_operator_authority(false);
    assert(isolated && !shared); // checks measured_operator_authority_rule as measured_operator_authority_rule with measured_capture_client::check_measured_operator_authority in measured_capture_boundary::measured_authority_cannot_bypass_generation_or_schema
}

pub fn check_measured_unique_output() {
    let new = measured_unique_output(false);
    let present = measured_unique_output(true);
    assert(new && !present); // checks measured_unique_output_rule as measured_unique_output_rule with measured_capture_client::check_measured_unique_output in measured_capture_boundary::measured_authority_cannot_bypass_generation_or_schema
}

pub fn check_measured_observer_revision() {
    let present = measured_observer_revision(Some(7));
    let zero = measured_observer_revision(Some(0));
    assert(present == Some(7u64) && zero is None); // checks measured_observer_revision_rule as measured_observer_revision_rule with measured_capture_client::check_measured_observer_revision in measured_capture_boundary::measured_snapshot_requires_verified_single_owner_with_overrun_witness
}

pub fn check_measured_binding_query_limit() {
    let limit = measured_binding_query_limit();
    assert(limit == 17); // checks measured_binding_query_limit_rule as measured_binding_query_limit_rule with measured_capture_client::check_measured_binding_query_limit in measured_capture_boundary::measured_snapshot_requires_verified_single_owner_with_overrun_witness
}

pub fn check_measured_binding_observation() {
    let exact = measured_binding_observation(15, "sandbox", "sandbox", true, Some("owner"), "owner");
    let limit = measured_binding_observation(16, "sandbox", "sandbox", true, Some("owner"), "owner");
    let other = measured_binding_observation(15, "sandbox", "sandbox", true, Some("foreign"), "owner");
    let unverified = measured_binding_observation(0, "sandbox", "sandbox", false, None, "owner");
    assert(exact && !limit && !other && !unverified); // checks measured_binding_observation_rule as measured_binding_observation_rule with measured_capture_client::check_measured_binding_observation in measured_capture_boundary::measured_snapshot_requires_verified_single_owner_with_overrun_witness
}

pub fn check_measured_binding_set() {
    let ready = measured_binding_set(1);
    let empty = measured_binding_set(0);
    assert(ready && !empty); // checks measured_binding_set_rule as measured_binding_set_rule with measured_capture_client::check_measured_binding_set in measured_capture_boundary::measured_snapshot_requires_verified_single_owner_with_overrun_witness
}

pub fn check_measured_source_metric() {
    let home = measured_source_metric(true, true);
    let wrong = measured_source_metric(true, false);
    assert(home && !wrong); // checks measured_source_metric_rule as measured_source_metric_rule with measured_capture_client::check_measured_source_metric in measured_capture_boundary::measured_selects_the_original_physical_source
}

pub fn check_measured_source_name() {
    let pvc = measured_source_name(true, "pvc", Some("pod"));
    let missing_pod = measured_source_name(false, "pvc", None);
    assert((pvc matches Some(name) && name@ == "pvc"@) && missing_pod is None); // checks measured_source_name_rule as measured_source_name_rule with measured_capture_client::check_measured_source_name in measured_capture_boundary::measured_selects_the_original_physical_source
}

pub fn check_measured_active_window() {
    let active = measured_active_window(MeasuredWindow { from: 5, to: 6 });
    let empty = measured_active_window(MeasuredWindow { from: 5, to: 5 });
    assert(active && !empty); // checks measured_active_window_rule as measured_active_window_rule with measured_capture_client::check_measured_active_window in measured_capture_boundary::measured_selects_the_original_physical_source
}

pub fn check_measured_source_identity() {
    let pvc_only = MeasuredSourceIdentity {
        pvc: Some("pvc"), retained_pvc: "pvc", pod: Some("other"), retained_pod: Some("pod"),
        container: Some("container"), retained_container: Some("container"),
    };
    let compute_only = MeasuredSourceIdentity {
        pvc: None, retained_pvc: "pvc", pod: Some("pod"), retained_pod: Some("pod"),
        container: Some("container"), retained_container: Some("container"),
    };
    let missing_container = MeasuredSourceIdentity {
        pvc: Some("pvc"), retained_pvc: "pvc", pod: Some("pod"), retained_pod: Some("pod"),
        container: None, retained_container: Some("container"),
    };
    let volume_match = measured_source_identity(true, pvc_only);
    let volume_missed = measured_source_identity(true, compute_only);
    let compute_match = measured_source_identity(false, compute_only);
    let foreign_pod = measured_source_identity(false, pvc_only);
    let no_container = measured_source_identity(false, missing_container);
    assert(volume_match && !volume_missed && compute_match && !foreign_pod && !no_container); // checks measured_source_identity_rule as measured_source_identity_rule with measured_capture_client::check_measured_source_identity in measured_capture_boundary::measured_selects_the_original_physical_source
}

pub fn check_measured_observation_budget() {
    let exact = measured_observation_budget(2047, 1);
    let overflow = measured_observation_budget(2047, 2);
    assert(exact && !overflow); // checks measured_observation_budget_rule as measured_observation_budget_rule with measured_capture_client::check_measured_observation_budget in measured_capture_boundary::measured_capture_does_not_admit_empty_or_over_budget_results
}

pub fn check_measured_no_observations() {
    let empty = measured_no_observations(0);
    let one = measured_no_observations(1);
    assert(empty && !one); // checks measured_no_observations_rule as measured_no_observations_rule with measured_capture_client::check_measured_no_observations in measured_capture_boundary::measured_capture_does_not_admit_empty_or_over_budget_results
}

}

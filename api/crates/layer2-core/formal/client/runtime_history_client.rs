use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus, OpExecPhase};
use layer2_core::sandbox::runtime_history_rules::*;
use vstd::prelude::*;

verus! {

fn a_recorded_interruption_needs_time_and_memory() {
    let epoch = interruption_record_valid(Some(0), 1);
    let missing = interruption_record_valid(None, 1);
    let empty = interruption_record_valid(Some(42), 0);
    assert(epoch && !missing && !empty); // checks interruption_record_rule with runtime_history_client::a_recorded_interruption_needs_time_and_memory in runtime_history::interruption_uses_the_exact_parsed_time_and_memory_limit
}

fn retained_provider_versions_match_byte_length_and_control_characters(value: &str) {
    use vstd::string::StringSliceAdditionalSpecFns;
    let valid = retained_resource_version_valid(value);
    let ghost acceptable = value@.len() > 0 && value.spec_bytes().len() <= 512
        && !(exists |index: int| 0 <= index < value@.len()
            && cma_sandbox_domain::home_recovery::control_character(#[trigger] value@[index]));
    assert(valid == acceptable); // checks retained_resource_version_rule with runtime_history_client::retained_provider_versions_match_byte_length_and_control_characters in runtime_history::provider_version_does_not_trim_or_accept_control_characters
}

fn either_recorded_terminal_stamp_settles_the_request(timestamp: &str) {
    let open = runtime_update_terminal(None, None);
    let completed = runtime_update_terminal(Some(timestamp), None);
    let failed = runtime_update_terminal(None, Some(timestamp));
    assert(!open && completed && failed); // checks runtime_update_terminal_rule with runtime_history_client::either_recorded_terminal_stamp_settles_the_request in runtime_history::either_terminal_stamp_settles_a_runtime_update
}

fn original_marker_alone_allows_a_parked_failure_to_settle(facts: LegacySettledUpdate) {
    let actual = legacy_settled_update(facts);
    let ghost expected = facts.rollback_settled && !facts.has_operation && facts.started
        && facts.has_failure && !facts.has_retained_transition
        && (facts.status is Active || facts.status is Paused);
    assert(actual == expected); // checks legacy_settled_update_rule with runtime_history_client::original_marker_alone_allows_a_parked_failure_to_settle in runtime_history::legacy_rollback_requires_every_retained_condition
}

fn only_a_started_numbered_revive_can_name_failed_allocation(fence: u64) {
    let old = failed_revive_candidate(MajorOpKind::ReviveSandbox, OpExecPhase::Executing, fence);
    let wrong = failed_revive_candidate(MajorOpKind::UpdateSandboxImage, OpExecPhase::Executing, 1);
    let rolled_back = failed_revive_candidate(MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback, 1);
    assert(old == (fence > 0) && !wrong && !rolled_back); // checks failed_revive_candidate_rule with runtime_history_client::only_a_started_numbered_revive_can_name_failed_allocation in runtime_history::failed_allocation_needs_the_original_revive_fence
}

fn the_deadline_matches_only_the_original_checked_clock() {
    let exact = failed_revive_deadline_matches(Some(12), 27, 12_027);
    let later = failed_revive_deadline_matches(Some(12), 27, 12_028);
    let missing = failed_revive_deadline_matches(None, 27, 12_027);
    let overflow = failed_revive_deadline_matches(Some(1), i64::MAX as u128, i64::MAX);
    assert(exact && !later && !missing && !overflow); // checks failed_revive_deadline_rule with runtime_history_client::the_deadline_matches_only_the_original_checked_clock in runtime_history::failed_allocation_deadline_keeps_exact_signed_milliseconds
}

fn recorded_origins_distinguish_trigger_refusal_and_lifecycle(origin: RecordedImageOrigin<'_>) {
    use layer2_core::sandbox::SandboxRuntimeImageOrigin;
    let managed = explicitly_managed_image(origin.explicit);
    let ghost expected = origin.explicit matches Some(kind) && (kind is ManagedDesktop || kind is ManagedMachine);
    assert(managed == expected); // checks explicitly_managed_image_rule with runtime_history_client::recorded_origins_distinguish_trigger_refusal_and_lifecycle in runtime_history::recorded_image_origin_preserves_explicit_authority_and_first_refusal

    let image = recorded_trigger_machine_image(origin);
    let ghost usable = origin.trigger
        && (origin.explicit matches Some(SandboxRuntimeImageOrigin::ManagedMachine))
        && origin.profile_image is None && !origin.has_custom_runtime
        && (origin.machine_image matches Some(pin) && pin@.len() > 0);
    assert((usable ==> image == origin.machine_image) && (!usable ==> image is None)); // checks recorded_trigger_machine_image_rule with runtime_history_client::recorded_origins_distinguish_trigger_refusal_and_lifecycle in runtime_history::recorded_image_origin_preserves_explicit_authority_and_first_refusal

    let result = validate_recorded_image_origin(origin);
    let ghost ordinary_ok = origin.explicit is None
        || (origin.lifecycle && (origin.profile_image matches Some(pin) && pin@.len() > 0)
            && (!origin.has_custom_runtime || !expected));
    let ghost exact = if origin.machine_image is Some {
        if usable { result is Ok } else { result matches Err(ImageOriginRefusal::TriggerMachineImage) }
    } else if ordinary_ok {
        result is Ok
    } else {
        result matches Err(ImageOriginRefusal::RuntimeImageOrigin)
    };
    assert(exact); // checks recorded_image_origin_rule with runtime_history_client::recorded_origins_distinguish_trigger_refusal_and_lifecycle in runtime_history::recorded_image_origin_preserves_explicit_authority_and_first_refusal
}

fn saved_update_time_and_version_are_exact(version: &str) {
    use vstd::string::StringSliceAdditionalSpecFns;
    let known = runtime_update_header(Some(0), version);
    let missing = runtime_update_header(None, version);
    assert((known matches Some(text) && text@ == version@) && missing is None); // checks runtime_update_header_rule with runtime_history_client::saved_update_time_and_version_are_exact in runtime_history::update_history_preserves_clock_version_and_terminal_shape

    let valid = runtime_update_version_valid(version);
    let ghost expected = cma_types::resource_access::has_non_whitespace(version@)
        && version.spec_bytes().len() <= 512
        && !cma_sandbox_domain::home_recovery::has_control_character(version@);
    assert(valid == expected); // checks runtime_update_version_rule with runtime_history_client::saved_update_time_and_version_are_exact in runtime_history::update_history_preserves_clock_version_and_terminal_shape

    let absent = optional_update_time_valid(None);
    let accepted = optional_update_time_valid(Some(Some(0)));
    let malformed = optional_update_time_valid(Some(None));
    assert(absent && accepted && !malformed); // checks optional_update_time_rule with runtime_history_client::saved_update_time_and_version_are_exact in runtime_history::update_history_preserves_clock_version_and_terminal_shape
}

fn terminal_update_shape_requires_the_original_payload(started: bool, completed: bool, failed: bool, payload: bool) {
    let valid = runtime_update_end_valid(started, completed, failed, payload);
    let ghost expected = (!completed && !failed)
        || (started && completed && !failed && !payload)
        || (started && failed && !completed && payload);
    assert(valid == expected); // checks runtime_update_end_rule with runtime_history_client::terminal_update_shape_requires_the_original_payload in runtime_history::update_history_preserves_clock_version_and_terminal_shape
}

fn suspended_authority_uses_the_exact_binding_and_home(
    status: SandboxStatus, generation: Option<u64>, high_water: u64, binding: u64,
) {
    let bounded = suspended_runtime_generation(generation, high_water);
    assert(bounded == (generation matches Some(saved) && 1 <= saved <= high_water)); // checks suspended_runtime_generation_rule with runtime_history_client::suspended_authority_uses_the_exact_binding_and_home in runtime_history::suspended_runtime_preserves_exact_generation_home_and_status
    let usable = suspended_runtime_status(status);
    assert(usable == (status is Paused || status is Reviving || status is Rotating || status is Failed || status is Retiring)); // checks suspended_runtime_status_rule with runtime_history_client::suspended_authority_uses_the_exact_binding_and_home in runtime_history::suspended_runtime_preserves_exact_generation_home_and_status
    let original = suspended_runtime_choice(Some(binding), false);
    let conflict = suspended_runtime_choice(Some(binding), true);
    let absent = suspended_runtime_choice(None::<u64>, true);
    assert((original matches Ok(Some(value)) && value == binding) && conflict is Err && absent matches Ok(None)); // checks suspended_runtime_choice_rule with runtime_history_client::suspended_authority_uses_the_exact_binding_and_home in runtime_history::suspended_runtime_preserves_exact_generation_home_and_status
    let exact = suspended_runtime_home(Some((false, true)));
    let released = suspended_runtime_home(Some((true, true)));
    let unbound = suspended_runtime_home(Some((false, false)));
    let missing = suspended_runtime_home(None);
    assert(exact && !released && !unbound && !missing); // checks suspended_runtime_home_rule with runtime_history_client::suspended_authority_uses_the_exact_binding_and_home in runtime_history::suspended_runtime_preserves_exact_generation_home_and_status
}

fn an_open_update_retains_the_original_request() {
    let absent = runtime_update_settled(None);
    let terminal = runtime_update_settled(Some((true, false)));
    let legacy = runtime_update_settled(Some((false, true)));
    let open = runtime_update_settled(Some((false, false)));
    assert(absent && terminal && legacy && !open); // checks runtime_update_settled_rule with runtime_history_client::an_open_update_retains_the_original_request in runtime_history::only_an_unsettled_request_is_read_as_open
    let read = #[verus_spec(result: Option<u8> => ensures result == Some(47))]
        || Some(47u8);
    proof {
        assert(open_runtime_update_has_one_answer(read)) by {
            assert(read.ensures((), Some(47u8)));
        }
    }
    let pending = open_runtime_update(open, read);
    let closed = open_runtime_update(terminal, || Some(59u8));
    assert(pending == Some(47u8) && closed is None); // checks open_runtime_update_rule with runtime_history_client::an_open_update_retains_the_original_request in runtime_history::only_an_unsettled_request_is_read_as_open
}

fn a_transition_keeps_every_recorded_header_field(header: RetainedTransitionHeader<'_>) {
    let valid = retained_transition_header(header);
    let ghost expected = header.sandbox@ == header.original_sandbox@
        && header.owner@ == header.original_owner@ && header.expected_revision < header.revision
        && !header.automatic && header.started && header.update_target@ == header.request_target@
        && header.predecessor < header.successor <= header.high_water;
    assert(valid == expected); // checks retained_transition_header_rule with runtime_history_client::a_transition_keeps_every_recorded_header_field in runtime_history::retained_transition_checks_original_custody_before_the_suspended_source
}

fn only_an_unfinished_revive_reads_its_exact_lease(operation: &str, target: &str) {
    let reviving = retained_transition_recheck(SandboxStatus::Reviving, false);
    let complete = retained_transition_recheck(SandboxStatus::Reviving, true);
    let rotating = retained_transition_recheck(SandboxStatus::Rotating, false);
    assert(reviving && !complete && !rotating); // checks retained_transition_recheck_rule with runtime_history_client::only_an_unfinished_revive_reads_its_exact_lease in runtime_history::retained_transition_checks_original_custody_before_the_suspended_source
    let lease = RetainedTransitionLease { operation, kind: MajorOpKind::ReviveSandbox, phase: OpExecPhase::Executing };
    let suspended = retained_transition_custody(Some(lease), operation, Some(target), target, 7, 7, true);
    let consumed = retained_transition_custody(Some(lease), operation, Some(target), target, 7, 7, false);
    let wrong_generation = retained_transition_custody(Some(lease), operation, Some(target), target, 7, 8, true);
    let missing_lease = retained_transition_custody(None, operation, Some(target), target, 7, 7, true);
    assert(suspended is CheckSuspended && consumed is Complete && wrong_generation is Refuse && missing_lease is Refuse); // checks retained_transition_custody_rule with runtime_history_client::only_an_unfinished_revive_reads_its_exact_lease in runtime_history::retained_transition_checks_original_custody_before_the_suspended_source
}

fn retained_source_requires_the_exact_policy_home_and_generation(uid: &str, home: &str, image: &str) {
    let good = retained_source_identity(1, true, Some(uid), uid);
    let absent = retained_source_identity(1, true, None, uid);
    let zero = retained_source_identity(0, true, Some(uid), uid);
    let bad_key = retained_source_identity(1, false, Some(uid), uid);
    assert(good && !absent && !zero && !bad_key); // checks retained_source_identity_rule with runtime_history_client::retained_source_requires_the_exact_policy_home_and_generation in runtime_history::retained_source_preserves_original_predecessor_and_a_real_change
    let exact = retained_source_binding(home, home, Some(8), 8, image, image);
    let changed = retained_source_binding(home, home, Some(9), 8, image, image);
    assert(exact && !changed); // checks retained_source_binding_rule with runtime_history_client::retained_source_requires_the_exact_policy_home_and_generation in runtime_history::retained_source_preserves_original_predecessor_and_a_real_change
    let same = retained_source_change(image, image, true, true);
    let policy_only = retained_source_change(image, image, false, true);
    assert(!same && policy_only); // checks retained_source_change_rule with runtime_history_client::retained_source_requires_the_exact_policy_home_and_generation in runtime_history::retained_source_preserves_original_predecessor_and_a_real_change
}

fn failed_provision_names_a_strictly_older_source_under_the_reservation(record: FailedProvisionRecord<'_>) {
    let exact = failed_provision_generations(5, 5, Some(4), 4);
    let tie = failed_provision_generations(5, 5, Some(5), 5);
    let changed = failed_provision_generations(5, 6, Some(4), 4);
    assert(exact && !tie && !changed); // checks failed_provision_generations_rule with runtime_history_client::failed_provision_names_a_strictly_older_source_under_the_reservation in runtime_history::failed_provision_rejects_competing_authority_and_wrong_generation
    let valid = failed_provision_record(record);
    proof { reveal_strlit("provisioning_failed"); }
    let ghost expected = record.status is Failed && record.owner@ == record.original_owner@
        && (record.failure_class matches Some(class) && class@ == "provisioning_failed"@)
        && !record.has_runtime && !record.has_work_lease && !record.has_provision
        && !record.has_home_recovery && record.same_source
        && (record.home_unreleased matches Some(current) && current)
        && !record.has_unpublished_recovery && !record.attempted_unpublished_recovery;
    assert(valid == expected); // checks failed_provision_record_rule with runtime_history_client::failed_provision_names_a_strictly_older_source_under_the_reservation in runtime_history::failed_provision_rejects_competing_authority_and_wrong_generation
}

}

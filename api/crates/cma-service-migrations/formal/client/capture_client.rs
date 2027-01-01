use cma_service_migrations::{
    attempts_fit, capture_byte, capture_fence_present, capture_release_acknowledged, capture_write,
    expected_release_token, fence_field, may_abandon_capture, nonnegative_timestamp,
    release_work_lease_valid, valid_admitted_fence, valid_capture_operation_fence,
    valid_capture_work_step, valid_release_authority_generation, valid_release_revision,
    resume_generation_plan, CaptureWrite, FenceField, ReleaseObservations, ResumeGeneration,
};
use vstd::prelude::*;

verus! {

pub fn fence_fields_distinguish_absence_and_the_original_value() {
    let missing = fence_field::<u8>("$record.revision", None);
    let present = fence_field("$record.revision", Some(0u8));
    assert(missing == FenceField::Missing { path: "$record.revision" } && present == FenceField::Equal { path: "$record.revision", value: 0u8 }); // checks fence_field_rule as capture-fence-field with capture::fence_fields_distinguish_absence_and_the_original_value in capture_rules::tests::capture_release_checks_exact_fence_and_revision
}

pub fn capture_release_checks_exact_fences() {
    let matching = valid_release_revision(9, Some(9));
    let different = valid_release_revision(9, Some(8));
    let zero = valid_release_revision(0, Some(0));
    assert(matching && !different && !zero); // checks release_revision_rule as capture-revision with capture::capture_release_checks_exact_fences in capture_rules::tests::capture_release_checks_exact_fence_and_revision
    let unfenced = valid_admitted_fence(5, None);
    let newest = valid_admitted_fence(5, Some(5));
    let future = valid_admitted_fence(5, Some(6));
    let nonpositive = valid_admitted_fence(0, None);
    assert(unfenced && newest && !future && !nonpositive); // checks admitted_fence_rule as capture-admitted-fence with capture::capture_release_checks_exact_fences in capture_rules::tests::capture_release_checks_exact_fence_and_revision
    let zero = valid_capture_operation_fence(0);
    let negative = valid_capture_operation_fence(-1);
    assert(zero && !negative); // checks capture_operation_fence_rule as capture-operation-fence with capture::capture_release_checks_exact_fences in capture_rules::tests::capture_release_checks_exact_fence_and_revision
    let read = capture_fence_present(Some(&1u8));
    let missing = capture_fence_present::<u8>(None);
    assert(read.is_ok() && (missing matches Err(text) && text@ == "predecessor checkpoint capture fence changed during convergence"@)); // checks capture_fence_presence_rule as capture-fence-present with capture::capture_release_checks_exact_fences in capture_rules::tests::capture_release_checks_exact_fence_and_revision
}

pub fn capture_release_confirms_one_write_with_the_envelope() {
    let older = capture_write(9, 11, 12);
    let later = capture_write(9, 13, 12);
    let overflow = capture_write(i64::MAX, 1, 0);
    assert(older == Some(CaptureWrite { revision: 10, epoch: 12 }) && later == Some(CaptureWrite { revision: 10, epoch: 13 }) && overflow.is_none()); // checks capture_write_rule as capture-write with capture::capture_release_confirms_one_write_with_the_envelope in capture_rules::tests::capture_release_checks_exact_fence_and_revision
    let single = capture_release_acknowledged(1);
    let none = capture_release_acknowledged(0);
    let many = capture_release_acknowledged(2);
    assert(single && !none && !many); // checks release_acknowledged_rule as capture-acknowledged with capture::capture_release_confirms_one_write_with_the_envelope in capture_rules::tests::capture_release_checks_exact_fence_and_revision
}

pub fn capture_release_uses_the_current_retained_parent() {
    let admitted = may_abandon_capture(ReleaseObservations {
        row_id: "parent", record_id: Some("parent"), row_status: "active",
        record_status: Some("active"), lifecycle_operation_present: false,
        capture_phase: Some("resume_writers"), epoch: 3, high_water: 0,
    });
    let foreign = may_abandon_capture(ReleaseObservations {
        row_id: "parent", record_id: Some("foreign"), row_status: "active",
        record_status: Some("active"), lifecycle_operation_present: false,
        capture_phase: Some("resume_writers"), epoch: 3, high_water: 0,
    });
    assert(admitted && !foreign); // checks release_observation_rule as capture-observation with capture::capture_release_uses_the_current_retained_parent in capture_rules::tests::capture_release_checks_exact_fence_and_revision
}

pub fn authority_precedes_the_next_number_and_matches_the_receipt() {
    let current = valid_release_authority_generation(4, Some(5));
    let future = valid_release_authority_generation(5, Some(5));
    let no_limit = valid_release_authority_generation(4, None);
    assert(current && !future && !no_limit); // checks release_authority_generation_rule as capture-authority-generation with capture::authority_precedes_the_next_number_and_matches_the_receipt in capture_rules::tests::capture_release_checks_work_and_authority
    let exact = expected_release_token("receipt", "receipt");
    let wrong = expected_release_token("receipt", "other");
    assert(exact && !wrong); // checks release_token_readback_rule as capture-token-readback with capture::authority_precedes_the_next_number_and_matches_the_receipt in capture_rules::tests::capture_release_checks_work_and_authority
    let zero = resume_generation_plan(0);
    let negative = resume_generation_plan(-1);
    let continuing = resume_generation_plan(3);
    assert(zero is Initial && negative is Invalid && continuing == ResumeGeneration::Continuation(3)); // checks resume_generation_rule as capture-resume-generation with capture::authority_precedes_the_next_number_and_matches_the_receipt in capture_rules::tests::capture_release_checks_work_and_authority
}

pub fn capture_work_requires_the_expected_step_and_valid_bounds() {
    let step = valid_capture_work_step(1, Some("run_lifecycle_operation"), 1);
    let missing = valid_capture_work_step(1, None, 1);
    let too_many = valid_capture_work_step(2, Some("run_lifecycle_operation"), 1);
    assert(step && !missing && !too_many); // checks capture_work_step_rule as capture-work-step with capture::capture_work_requires_the_expected_step_and_valid_bounds in capture_rules::tests::capture_release_checks_work_and_authority
    let current = release_work_lease_valid(3, 1, 2);
    let stale = release_work_lease_valid(3, 2, 2);
    let additional = release_work_lease_valid(4, 1, 2);
    assert(current && !stale && !additional); // checks capture_work_lease_rule as capture-work-lease with capture::capture_work_requires_the_expected_step_and_valid_bounds in capture_rules::tests::capture_release_checks_work_and_authority
    let maximum = attempts_fit(4_294_967_295);
    let over = attempts_fit(4_294_967_296);
    let negative = attempts_fit(-1);
    assert(maximum && !over && !negative); // checks attempts_fit_rule as capture-attempts-fit with capture::capture_work_requires_the_expected_step_and_valid_bounds in capture_rules::tests::capture_release_checks_work_and_authority
    let byte = capture_byte(Some(255));
    let wide = capture_byte(Some(256));
    let absent = capture_byte(None);
    assert(byte && !wide && !absent); // checks capture_byte_rule as capture-byte with capture::capture_work_requires_the_expected_step_and_valid_bounds in capture_rules::tests::capture_release_checks_work_and_authority
    let epoch = nonnegative_timestamp(Some(0));
    let before = nonnegative_timestamp(Some(-1));
    let invalid = nonnegative_timestamp(None);
    assert(epoch && !before && !invalid); // checks positive_timestamp_rule as capture-timestamp with capture::capture_work_requires_the_expected_step_and_valid_bounds in capture_rules::tests::capture_release_checks_work_and_authority
}

}

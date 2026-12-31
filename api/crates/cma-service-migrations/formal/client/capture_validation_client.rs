use cma_service_migrations::{
    capture_byte_array, capture_nonempty_text, capture_retirement_array_budget, capture_runtime_generation, capture_timestamp_byte,
    capture_timestamp_shape, plan_capture_boot, plan_capture_recovery_field, plan_capture_work_field,
    valid_capture_authority_key, valid_capture_execution, valid_capture_grant_field,
    valid_capture_hold_key, valid_capture_retirement_grant, valid_capture_retirement_scope,
    valid_capture_runtime_field, CaptureBoot, CaptureBootPlan, CaptureFieldValue,
    CaptureRecoveryField, CaptureWorkField,
};
use vstd::prelude::*;

verus! {

pub fn capture_timestamp_has_exact_width_and_separators() {
    let allowed = capture_timestamp_byte(17, 53);
    let invalid = capture_timestamp_byte(17, 54);
    let separator = capture_timestamp_byte(10, 84);
    assert(allowed && !invalid && separator); // checks capture_timestamp_byte_rule as capture-timestamp-byte with validation::capture_timestamp_has_exact_width_and_separators in capture_validation::tests::timestamp_custody
    let empty = capture_timestamp_shape(&[]);
    assert(!empty); // checks capture_timestamp_shape_rule as capture-timestamp-shape with validation::capture_timestamp_has_exact_width_and_separators in capture_validation::tests::timestamp_custody
}

pub fn capture_runtime_requires_the_typed_original_identity() {
    proof { reveal_strlit(""); reveal_strlit("runtime"); }
    let id = capture_nonempty_text(Some("runtime"));
    let empty = capture_nonempty_text(Some(""));
    assert(id && !empty); // checks capture_text_rule as capture-nonempty-text with validation::capture_runtime_requires_the_typed_original_identity in capture_validation::tests::runtime_custody
    let initial = capture_runtime_generation(None);
    let current = capture_runtime_generation(Some(3));
    let invalid = capture_runtime_generation(Some(0));
    assert(initial && current && !invalid); // checks capture_runtime_generation_rule as capture-runtime-generation with validation::capture_runtime_requires_the_typed_original_identity in capture_validation::tests::runtime_custody
    let named = plan_capture_boot(CaptureBoot::Text("boot"), Some(3));
    let unbound = plan_capture_boot(CaptureBoot::Text("boot"), None);
    let missing = plan_capture_boot(CaptureBoot::Absent, None);
    let wrong_type = plan_capture_boot(CaptureBoot::Invalid, Some(3));
    assert((named matches CaptureBootPlan::Check(text) && text == "boot") && unbound is Refuse && missing is Accept && wrong_type is Refuse); // checks capture_boot_plan_rule as capture-boot-plan with validation::capture_runtime_requires_the_typed_original_identity in capture_validation::tests::runtime_custody
    let runtime = valid_capture_runtime_field("runtime_id");
    let unrecognized = valid_capture_runtime_field("agent_id");
    assert(runtime && !unrecognized); // checks capture_runtime_field_rule as capture-runtime-field with validation::capture_runtime_requires_the_typed_original_identity in capture_validation::tests::runtime_custody
}

pub fn capture_work_classifies_evidence_and_preserves_effect_limits() {
    let execution = plan_capture_work_field("execution", CaptureFieldValue::Document(42u8));
    let bad_protocol = plan_capture_work_field::<u8>("authority_protocol", CaptureFieldValue::Text("legacy"));
    let null_execution = plan_capture_work_field::<u8>("execution", CaptureFieldValue::Null);
    assert((execution matches CaptureWorkField::Execution(original) && original == 42u8) && bad_protocol is Refuse && null_execution is Accept); // checks capture_work_field_rule as capture-work-field with validation::capture_work_classifies_evidence_and_preserves_effect_limits in capture_validation::tests::work_custody
    let last = valid_capture_execution(3, Some(0), Some(10), Some(4_294_967_295));
    let over = valid_capture_execution(3, Some(0), Some(10), Some(4_294_967_296));
    let extra = valid_capture_execution(4, Some(0), Some(10), Some(1));
    assert(last && !over && !extra); // checks capture_execution_rule as capture-execution with validation::capture_work_classifies_evidence_and_preserves_effect_limits in capture_validation::tests::work_custody
    let admitted = plan_capture_recovery_field("admitted", CaptureFieldValue::Document(9u8));
    let optional = plan_capture_recovery_field::<u8>("admitted", CaptureFieldValue::Null);
    let incompatible = plan_capture_recovery_field::<u8>("previous_token_generation", CaptureFieldValue::Number(-1));
    assert((admitted matches CaptureRecoveryField::VerifyAuthority(original) && original == 9u8) && optional is Accept && incompatible is Refuse); // checks capture_recovery_field_rule as capture-recovery-field with validation::capture_work_classifies_evidence_and_preserves_effect_limits in capture_validation::tests::work_custody
    let null = valid_capture_grant_field::<u8>("token_generation", CaptureFieldValue::Null);
    let expired = valid_capture_grant_field::<u8>("token_generation", CaptureFieldValue::Number(-1));
    assert(null && !expired); // checks capture_grant_field_rule as capture-grant-field with validation::capture_work_classifies_evidence_and_preserves_effect_limits in capture_validation::tests::work_custody
}

pub fn capture_authority_requires_exact_fields_and_byte_values() {
    let valid: &[Option<i64>] = &[Some(0), Some(255)];
    let out_of_range: &[Option<i64>] = &[Some(256)];
    assert(valid@ =~= seq![Some(0i64), Some(255i64)]);
    assert(out_of_range@ =~= seq![Some(256i64)]);
    let exact = capture_byte_array(valid, 2);
    let too_long = capture_byte_array(valid, 1);
    let invalid = capture_byte_array(out_of_range, 1);
    assert(exact && !too_long && !invalid); // checks capture_byte_array_rule as capture-byte-array with validation::capture_authority_requires_exact_fields_and_byte_values in capture_validation::tests::authority_custody
    let known_hold = valid_capture_hold_key("checkpoint_epoch");
    let foreign_hold = valid_capture_hold_key("writer_resume_token");
    assert(known_hold && !foreign_hold); // checks capture_hold_key_rule as capture-hold-key with validation::capture_authority_requires_exact_fields_and_byte_values in capture_validation::tests::authority_custody
    let known_authority = valid_capture_authority_key("writer_resume_token");
    let foreign_authority = valid_capture_authority_key("checkpoint_epoch");
    assert(known_authority && !foreign_authority); // checks capture_authority_key_rule as capture-authority-key with validation::capture_authority_requires_exact_fields_and_byte_values in capture_validation::tests::authority_custody
}

pub fn capture_retirement_requires_its_scope_and_grant(scope: &[Option<i64>], grant: &[Option<i64>])
    requires
        scope@.len() == 32, grant@.len() == 16,
        forall |index: int| 0 <= index < scope@.len() ==> #[trigger] scope@[index] == Some(0i64),
        forall |index: int| 0 <= index < grant@.len() ==> #[trigger] grant@[index] == Some(255i64),
{
    let bounded = capture_retirement_array_budget(32);
    let oversized = capture_retirement_array_budget(33);
    assert(bounded && !oversized); // checks capture_retirement_array_budget_rule as capture-retirement-array-budget with validation::capture_retirement_requires_its_scope_and_grant in capture_validation::tests::authority_custody
    let valid_scope = valid_capture_retirement_scope(Some(scope), Some(0));
    let wrong_scope = valid_capture_retirement_scope(Some(grant), Some(0));
    let missing_scope = valid_capture_retirement_scope(None, Some(0));
    assert(valid_scope && !wrong_scope && !missing_scope); // checks capture_retirement_scope_rule as capture-retirement-scope with validation::capture_retirement_requires_its_scope_and_grant in capture_validation::tests::authority_custody
    let valid_grant = valid_capture_retirement_grant(Some(grant), Some(scope), Some(0));
    let swapped = valid_capture_retirement_grant(Some(scope), Some(grant), Some(0));
    let stale = valid_capture_retirement_grant(Some(grant), Some(scope), Some(-1));
    assert(valid_grant && !swapped && !stale); // checks capture_retirement_grant_rule as capture-retirement-grant with validation::capture_retirement_requires_its_scope_and_grant in capture_validation::tests::authority_custody
}

}

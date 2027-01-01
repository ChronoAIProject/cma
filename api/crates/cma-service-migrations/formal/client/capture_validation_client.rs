use cma_service_migrations::{
    capture_byte_array, capture_nonempty_text, capture_retirement_array_budget, capture_runtime_generation, capture_timestamp_byte,
    capture_timestamp_shape, plan_capture_boot, plan_capture_recovery_field, plan_capture_work_field,
    valid_capture_authority_key, valid_capture_execution, valid_capture_grant_field,
    valid_capture_hold_key, valid_capture_retirement_grant, valid_capture_retirement_scope,
    valid_capture_runtime_field, CaptureBoot, CaptureBootPlan, CaptureFieldValue,
    CaptureRecoveryField, CaptureWorkField,
};
use vstd::prelude::*;
use cma_service_migrations::{
    capture_grant_fields_valid, capture_keys_known, capture_recovery_field_rule,
    capture_recovery_fields_rule, capture_recovery_fields_valid, capture_runtime_texts_valid,
    capture_retirement_authority_rule, capture_retirement_authority_valid,
    capture_retirement_recovery_answers, capture_retirement_recovery_rule,
    capture_retirement_recovery_valid, one_answer_per_recovery_authority,
    one_capture_field_projection, scope_bytes, CaptureKeySet,
};

verus! {

pub fn check_capture_key_lists() {
    let empty = capture_keys_known(&[], CaptureKeySet::Runtime);
    let runtime = capture_keys_known(&["runtime_id"], CaptureKeySet::Runtime);
    let hold = capture_keys_known(&["authority", "runtime", "work"], CaptureKeySet::Hold);
    let authority = capture_keys_known(&["operation_id", "generation"], CaptureKeySet::Authority);
    let bad_tail = capture_keys_known(&["runtime_id", "runtime_version", "foreign"], CaptureKeySet::Runtime);
    let bad_head = capture_keys_known(&["foreign", "runtime", "work"], CaptureKeySet::Hold);
    let wrong_authority = capture_keys_known(&["operation_id", "runtime"], CaptureKeySet::Authority);
    assert(empty && runtime && hold && authority && !bad_tail && !bad_head && !wrong_authority); // checks capture_keys_known_rule with validation::check_capture_key_lists in capture_validation::tests::authority_custody
}

pub fn check_capture_runtime_texts() {
    proof { reveal_strlit(""); reveal_strlit("runtime"); reveal_strlit("version"); }
    let empty = capture_runtime_texts_valid(&[]);
    let single = capture_runtime_texts_valid(&[Some("runtime")]);
    let all = capture_runtime_texts_valid(&[Some("runtime"), Some("version")]);
    let bad_tail = capture_runtime_texts_valid(&[Some("runtime"), Some("")]);
    let bad_head = capture_runtime_texts_valid(&[None, Some("version")]);
    assert(empty && single && all && !bad_tail && !bad_head); // checks capture_runtime_texts_rule with validation::check_capture_runtime_texts in capture_validation::tests::runtime_custody
}

pub fn check_capture_grant_fields() {
    use CaptureFieldValue::*;
    let empty = capture_grant_fields_valid::<()>(&[]);
    let one = capture_grant_fields_valid::<()>(&[("grant", Other)]);
    let all = capture_grant_fields_valid::<()>(&[("grant", Other), ("scope", Other), ("token_generation", Number(2))]);
    let tail = capture_grant_fields_valid::<()>(&[("grant", Other), ("token_generation", Number(-1))]);
    let head = capture_grant_fields_valid::<()>(&[("foreign", Other), ("grant", Other)]);
    assert(empty && one && all && !tail && !head); // checks capture_grant_fields_rule with validation::check_capture_grant_fields in capture_validation::tests::work_custody
}

pub fn check_capture_recovery_fields() {
    use CaptureFieldValue::*;
    let authority = |retained: bool| -> (out: bool) ensures out == retained { retained };
    let empty = capture_recovery_fields_valid(&[], authority);
    let one = capture_recovery_fields_valid(&[("admitted", Document(true))], authority);
    let all = capture_recovery_fields_valid(&[("expected_scope", Other), ("admitted", Document(true))], authority);
    let tail = capture_recovery_fields_valid(&[("expected_scope", Other), ("admitted", Document(false))], authority);
    let head = capture_recovery_fields_valid(&[("previous_token_generation", Number(-1)), ("admitted", Document(true))], authority);
    assert(empty && one && all && !tail && !head); // checks capture_recovery_fields_rule with validation::check_capture_recovery_fields in capture_validation::tests::work_custody
}

proof fn capture_recovery_authority_has_one_answer<T, F: Fn(T) -> bool>(
    fields: Seq<(&str, CaptureFieldValue<'_, T>)>, authority: F,
    index: int, admitted: T, first: bool, second: bool,
)
    requires
        one_answer_per_recovery_authority(fields, authority),
        0 <= index < fields.len(),
        fields[index].1 == CaptureFieldValue::Document(admitted),
        capture_recovery_field_rule(fields[index].0, &fields[index].1, &CaptureRecoveryField::VerifyAuthority(admitted)),
        authority.ensures((admitted,), first), authority.ensures((admitted,), second),
    ensures first == second,
{
    assert(authority.ensures((admitted,), true) == !authority.ensures((admitted,), false));
}

proof fn capture_recovery_fields_valid_has_one_answer<T, F: Fn(T) -> bool>(
    fields: &[(&str, CaptureFieldValue<'_, T>)], authority: F, first: bool, second: bool,
)
    requires
        one_answer_per_recovery_authority(fields@, authority),
        capture_recovery_fields_rule(fields@, authority, first),
        capture_recovery_fields_rule(fields@, authority, second),
    ensures first == second,
{
}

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

pub fn check_capture_retirement_authority(grant: &[Option<i64>], scope: &[Option<i64>])
    requires scope_bytes(Some(grant), 16), scope_bytes(Some(scope), 32),
{
    use CaptureFieldValue::*;
    let mut known_rows: Vec<(&str, CaptureFieldValue<'_, ()>)> = Vec::new();
    known_rows.push(("grant", Other));
    known_rows.push(("token_generation", Number(0)));
    let ghost known_answer = known_rows;
    let ghost known_view = known_rows@;
    let known = move || -> (fields: Vec<(&str, CaptureFieldValue<'_, ()>)>)
        ensures fields@ == known_view
    { known_rows };
    let mut unknown_rows: Vec<(&str, CaptureFieldValue<'_, ()>)> = Vec::new();
    unknown_rows.push(("grant", Other));
    unknown_rows.push(("foreign", Other));
    let ghost unknown_answer = unknown_rows;
    let ghost unknown_view = unknown_rows@;
    let unknown = move || -> (fields: Vec<(&str, CaptureFieldValue<'_, ()>)>)
        ensures fields@ == unknown_view
    { unknown_rows };
    proof {
        assert(known.ensures((), known_answer));
        assert(unknown.ensures((), unknown_answer));
        assert(one_capture_field_projection(known));
        assert(one_capture_field_projection(unknown));
        assert(cma_service_migrations::capture_grant_fields_rule(known_view)) by {
            assert forall |i: int| 0 <= i < known_view.len() implies
                cma_service_migrations::capture_grant_field_rule((#[trigger] known_view[i]).0, &known_view[i].1, true) by {
                assert(i == 0 || i == 1);
            }
        };
        assert(!cma_service_migrations::capture_grant_field_rule(unknown_view[1].0, &unknown_view[1].1, true));
        assert(!cma_service_migrations::capture_grant_fields_rule(unknown_view));
    }
    let valid = capture_retirement_authority_valid(Some(grant), Some(scope), Some(0), known);
    let invalid_time = capture_retirement_authority_valid(Some(grant), Some(scope), Some(-1), || Vec::<(&str, CaptureFieldValue<'_, ()>)>::new());
    let invalid_fields = capture_retirement_authority_valid(Some(grant), Some(scope), Some(0), unknown);
    assert(valid && !invalid_time && !invalid_fields); // checks capture_retirement_authority_rule with validation::check_capture_retirement_authority in capture_validation::tests::retirement_authority_checks_header_before_fields
}

proof fn capture_retirement_authority_has_one_answer<'a, T, F>(
    grant: Option<&[Option<i64>]>, scope: Option<&[Option<i64>]>, stamp: Option<i64>, project: F,
    one: bool, other: bool,
)
    where F: FnOnce() -> Vec<(&'a str, CaptureFieldValue<'a, T>)>,
    requires
        cma_service_migrations::capture_retirement_grant_rule(grant, scope, stamp, true) ==> one_capture_field_projection(project),
        capture_retirement_authority_rule(grant, scope, stamp, project, one),
        capture_retirement_authority_rule(grant, scope, stamp, project, other),
    ensures one == other,
{}

pub fn check_capture_retirement_recovery(scope: &[Option<i64>])
    requires scope_bytes(Some(scope), 32),
{
    use CaptureFieldValue::*;
    let mut projected_rows: Vec<(&str, CaptureFieldValue<'_, bool>)> = Vec::new();
    projected_rows.push(("expected_scope", Other));
    projected_rows.push(("admitted", Document(true)));
    let ghost projected_answer = projected_rows;
    let ghost projected_view = projected_rows@;
    let projected = move || -> (fields: Vec<(&str, CaptureFieldValue<'_, bool>)>)
        ensures fields@ == projected_view
    { projected_rows };
    let accept = |value: bool| -> (accepted: bool) ensures accepted == value { value };
    proof {
        assert(projected.ensures((), projected_answer));
        assert(one_capture_field_projection(projected));
        assert(one_answer_per_recovery_authority(projected_view, accept));
        assert(capture_recovery_fields_rule(projected_view, accept, true)) by {
            assert forall |i: int| 0 <= i < projected_view.len() implies
                cma_service_migrations::capture_recovery_field_accepted(#[trigger] projected_view[i], accept) by {
                assert(i == 0 || i == 1);
            }
        };
        assert(capture_retirement_recovery_answers(Some(scope), Some(0), projected, accept));
    }
    let valid = capture_retirement_recovery_valid(Some(scope), Some(0), projected, accept);
    let invalid_scope = capture_retirement_recovery_valid(None, Some(0), Vec::new, accept);
    let mut refused_rows: Vec<(&str, CaptureFieldValue<'_, bool>)> = Vec::new();
    refused_rows.push(("expected_scope", Other));
    refused_rows.push(("admitted", Document(false)));
    let ghost refused_answer = refused_rows;
    let ghost refused_view = refused_rows@;
    let refused = move || -> (fields: Vec<(&str, CaptureFieldValue<'_, bool>)>)
        ensures fields@ == refused_view
    { refused_rows };
    proof {
        assert(refused.ensures((), refused_answer));
        assert(one_capture_field_projection(refused));
        assert(one_answer_per_recovery_authority(refused_view, accept));
        assert(!cma_service_migrations::capture_recovery_field_accepted(refused_view[1], accept));
        assert(capture_recovery_fields_rule(refused_view, accept, false));
        assert(capture_retirement_recovery_answers(Some(scope), Some(0), refused, accept));
    }
    let invalid_authority = capture_retirement_recovery_valid(Some(scope), Some(0), refused, accept);
    assert(valid && !invalid_scope && !invalid_authority); // checks capture_retirement_recovery_rule with validation::check_capture_retirement_recovery in capture_validation::tests::retirement_recovery_checks_header_before_authority
}

proof fn capture_retirement_recovery_has_one_answer<'a, T, F, A>(
    scope: Option<&[Option<i64>]>, stamp: Option<i64>, project: F, authority: A,
    one: bool, other: bool,
)
    where F: FnOnce() -> Vec<(&'a str, CaptureFieldValue<'a, T>)>, A: Fn(T) -> bool,
    requires
        capture_retirement_recovery_answers(scope, stamp, project, authority),
        capture_retirement_recovery_rule(scope, stamp, project, authority, one),
        capture_retirement_recovery_rule(scope, stamp, project, authority, other),
    ensures one == other,
{}

}

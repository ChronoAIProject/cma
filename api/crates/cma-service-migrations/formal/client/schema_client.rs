use cma_service_migrations::{
    can_report_absent_namespace, check_marker_history, exact_index_action, index_options_match,
    migration_update, namespace_missing, needs_schema_name, optional_duration_equal, same_index_name,
    schema_absence_failed, schema_inspection_missing, schema_mode, text_index_key,
    text_language_matches, version_marker_plan, ExactIndexAction, IndexFields, SchemaMode, UpdatePlan,
};
use vstd::prelude::*;

verus! {

pub fn schema_preserves_effect_selection_and_observed_absence() {
    let describe = schema_mode(true, true);
    let inspect = schema_mode(false, true);
    let apply = schema_mode(false, false);
    assert(describe is Describe && inspect is Inspect && apply is Apply); // checks schema_mode_rule as schema-mode with schema::schema_preserves_effect_selection_and_observed_absence in schema_rules::tests::schema_effect_custody
    let one = migration_update(false, true);
    let many = migration_update(true, false);
    assert(one == UpdatePlan::One { upsert: true } && many == UpdatePlan::Many { upsert: false }); // checks migration_update_rule as schema-update with schema::schema_preserves_effect_selection_and_observed_absence in schema_rules::tests::schema_effect_custody
    let found = schema_absence_failed(Some(&2u8));
    let empty = schema_absence_failed::<u8>(None);
    assert(found && !empty); // checks schema_absence_rule as schema-absence with schema::schema_preserves_effect_selection_and_observed_absence in schema_rules::tests::schema_effect_custody
    let empty = check_marker_history::<u8>(None);
    let foreign = check_marker_history(Some(&2u8));
    assert(empty is Ok && (foreign matches Err(reason) && reason@ == "unsupported legacy migration history"@)); // checks schema_history_rule as schema-history with schema::schema_preserves_effect_selection_and_observed_absence in schema_rules::tests::schema_effect_custody
}

pub fn index_inspection_checks_presence_and_refuses_unqualified_drift() {
    let missing = namespace_missing(Some(26));
    let other = namespace_missing(Some(48));
    assert(missing && !other); // checks namespace_missing_rule as schema-namespace with schema::index_inspection_checks_presence_and_refuses_unqualified_drift in schema_rules::tests::schema_index_custody
    let inspection = can_report_absent_namespace(Some(26), SchemaMode::Inspect);
    let apply = can_report_absent_namespace(Some(26), SchemaMode::Apply);
    let wrong_error = can_report_absent_namespace(Some(48), SchemaMode::Inspect);
    assert(inspection && !apply && !wrong_error); // checks absent_namespace_rule as schema-absent-namespace with schema::index_inspection_checks_presence_and_refuses_unqualified_drift in schema_rules::tests::schema_index_custody
    let accepted = exact_index_action(true, SchemaMode::Apply);
    let predecessor = exact_index_action(false, SchemaMode::Inspect);
    let rejected = exact_index_action(false, SchemaMode::Apply);
    assert(accepted is Accepted && predecessor is InspectPredecessor && rejected is Refuse); // checks exact_index_action_rule as schema-exact-index with schema::index_inspection_checks_presence_and_refuses_unqualified_drift in schema_rules::tests::schema_index_custody
    let covered = schema_inspection_missing(true);
    let drift = schema_inspection_missing(false);
    assert(covered is Ok && (drift matches Err(reason) && reason@ == "migration index inventory drift"@)); // checks schema_inspection_missing_rule as schema-inspection-missing with schema::index_inspection_checks_presence_and_refuses_unqualified_drift in schema_rules::tests::schema_index_custody
}

pub fn index_options_use_exact_name_flags_and_duration() {
    let matched = index_options_match(
        IndexFields { name: Some("old"), unique: None, sparse: Some(false), hidden: None, expire_after: Some((7, 3)), collation_present: false },
        IndexFields { name: Some("old"), unique: Some(false), sparse: None, hidden: None, expire_after: Some((7, 3)), collation_present: false },
    );
    let foreign = index_options_match(
        IndexFields { name: Some("old"), unique: None, sparse: None, hidden: None, expire_after: None, collation_present: false },
        IndexFields { name: Some("new"), unique: None, sparse: None, hidden: None, expire_after: None, collation_present: false },
    );
    assert(matched && !foreign); // checks index_options_rule as schema-index-options with schema::index_options_use_exact_name_flags_and_duration in schema_rules::tests::schema_index_custody
    let equal = optional_duration_equal(Some((5, 4)), Some((5, 4)));
    let nanos = optional_duration_equal(Some((5, 5)), Some((5, 4)));
    let missing = optional_duration_equal(None, Some((5, 4)));
    assert(equal && !nanos && !missing); // checks duration_equal_rule as schema-duration with schema::index_options_use_exact_name_flags_and_duration in schema_rules::tests::schema_index_custody
    let conflict = same_index_name(Some("existing"), Some("existing"));
    let different = same_index_name(Some("existing"), Some("different"));
    let absent = same_index_name(None, None);
    assert(conflict && !different && !absent); // checks index_name_conflict_rule as schema-index-name with schema::index_options_use_exact_name_flags_and_duration in schema_rules::tests::schema_index_custody
    let unnamed = needs_schema_name(None);
    let named = needs_schema_name(Some(""));
    assert(unnamed && !named); // checks schema_name_rule as schema-generate-name with schema::index_options_use_exact_name_flags_and_duration in schema_rules::tests::schema_index_custody
}

pub fn text_index_check_preserves_exact_language_and_text_tag() {
    let text = text_index_key(Some("text"));
    let numeric_key = text_index_key(None);
    let wrong = text_index_key(Some("TEXT"));
    assert(text && !numeric_key && !wrong); // checks text_index_key_rule as schema-text-tag with schema::text_index_check_preserves_exact_language_and_text_tag in schema_rules::tests::schema_index_custody
    let defaulted = text_language_matches(None, Some("english"), "english");
    let explicit = text_language_matches(Some("german"), Some("german"), "english");
    let wrong = text_language_matches(Some("german"), Some("english"), "english");
    assert(defaulted && explicit && !wrong); // checks text_language_rule as schema-language with schema::text_index_check_preserves_exact_language_and_text_tag in schema_rules::tests::schema_index_custody
}

pub fn marker_args_remain_bound_to_the_actual_version_history() {
    let versions: &[i32] = &[1, 3];
    let required = version_marker_plan("ledger", "marker", "schema", versions, 3, 14u8, true);
    assert(required.collection == "ledger" && required.id == "marker" && required.field == "schema" && required.recognized == versions && required.target == 3 && required.additional_fields == 14u8 && required.strict_int32); // checks version_marker_plan_rule as schema-marker-plan with schema::marker_args_remain_bound_to_the_actual_version_history in schema_rules::tests::schema_effect_custody
}

}

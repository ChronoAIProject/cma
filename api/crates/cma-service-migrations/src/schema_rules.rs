//! Select schema effects and check index properties from decoded observations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("schema_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SchemaMode {
    Describe,
    Inspect,
    Apply,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures schema_mode_rule(describing, inspecting, result)))]
pub fn schema_mode(describing: bool, inspecting: bool) -> SchemaMode {
    if describing {
        SchemaMode::Describe
    } else if inspecting {
        SchemaMode::Inspect
    } else {
        SchemaMode::Apply
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum UpdatePlan {
    One { upsert: bool },
    Many { upsert: bool },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures migration_update_rule(many, upsert, result)))]
pub fn migration_update(many: bool, upsert: bool) -> UpdatePlan {
    if many { UpdatePlan::Many { upsert } } else { UpdatePlan::One { upsert } }
}

// MongoDB 8.0.13 defines NamespaceNotFound as 26 in src/mongo/base/error_codes.yml.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const NAMESPACE_NOT_FOUND: i32 = 26;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures namespace_missing_rule(command_code, result)))]
pub fn namespace_missing(command_code: Option<i32>) -> bool {
    matches!(command_code, Some(code) if code == NAMESPACE_NOT_FOUND)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct IndexFields<'a> {
    pub name: Option<&'a str>,
    pub unique: Option<bool>,
    pub sparse: Option<bool>,
    pub hidden: Option<bool>,
    pub expire_after: Option<(u64, u32)>,
    pub collation_present: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures index_options_rule(&expected, &actual, result)))]
pub fn index_options_match(expected: IndexFields<'_>, actual: IndexFields<'_>) -> bool {
    (expected.name.is_none() || matches!((expected.name, actual.name), (Some(want), Some(have)) if want == have))
        && matches!(expected.unique, Some(true)) == matches!(actual.unique, Some(true))
        && matches!(expected.sparse, Some(true)) == matches!(actual.sparse, Some(true))
        && matches!(expected.hidden, Some(true)) == matches!(actual.hidden, Some(true))
        && optional_duration_equal(expected.expire_after, actual.expire_after)
        && !expected.collation_present && !actual.collation_present
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures duration_equal_rule(expected, actual, result)))]
pub fn optional_duration_equal(expected: Option<(u64, u32)>, actual: Option<(u64, u32)>) -> bool {
    match (expected, actual) {
        (None, None) => true,
        (Some((a, b)), Some((c, d))) => a == c && b == d,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures text_index_key_rule(value, result)))]
pub fn text_index_key(value: Option<&str>) -> bool {
    matches!(value, Some(kind) if kind == "text")
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures text_language_rule(expected, observed, default, result)))]
pub fn text_language_matches(expected: Option<&str>, observed: Option<&str>, default: &str) -> bool {
    matches!(observed, Some(value) if value == expected.unwrap_or(default))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures index_name_conflict_rule(requested, present, result)))]
pub fn same_index_name(requested: Option<&str>, present: Option<&str>) -> bool {
    matches!((requested, present), (Some(requested), Some(present)) if requested == present)
}


#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures schema_absence_rule(observation, result)))]
pub fn schema_absence_failed<T>(observation: Option<&T>) -> bool {
    observation.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures schema_history_rule(observation, result)))]
pub fn check_marker_history<T>(observation: Option<&T>) -> Result<(), &'static str> {
    if observation.is_some() {
        Err("unsupported legacy migration history")
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures schema_name_rule(name, result)))]
pub fn needs_schema_name(name: Option<&str>) -> bool {
    name.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ExactIndexAction {
    Accepted,
    InspectPredecessor,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_index_action_rule(accepts_observed_inventory, mode, result)))]
pub fn exact_index_action(accepts_observed_inventory: bool, mode: SchemaMode) -> ExactIndexAction {
    if accepts_observed_inventory {
        ExactIndexAction::Accepted
    } else if matches!(mode, SchemaMode::Inspect) {
        ExactIndexAction::InspectPredecessor
    } else {
        ExactIndexAction::Refuse
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures absent_namespace_rule(command_code, mode, result)))]
pub fn can_report_absent_namespace(command_code: Option<i32>, mode: SchemaMode) -> bool {
    matches!(mode, SchemaMode::Inspect) && namespace_missing(command_code)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MarkerPlan<'a, T> {
    pub collection: &'a str,
    pub id: &'a str,
    pub field: &'a str,
    pub recognized: &'a [i32],
    pub target: i32,
    pub additional_fields: T,
    pub strict_int32: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures version_marker_plan_rule(collection, id, field, recognized, target, fields, strict_int32, &result)))]
pub fn version_marker_plan<'a, T>(
    collection: &'a str,
    id: &'a str,
    field: &'a str,
    recognized: &'a [i32],
    target: i32,
    fields: T,
    strict_int32: bool,
) -> MarkerPlan<'a, T> {
    MarkerPlan {
        collection, id, field, recognized, target, additional_fields: fields, strict_int32,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures schema_inspection_missing_rule(inspection_completed, result)))]
pub fn schema_inspection_missing(inspection_completed: bool) -> Result<(), &'static str> {
    if inspection_completed {
        Ok(())
    } else {
        Err("migration index inventory drift")
    }
}


#[cfg(test)]
#[path = "schema_rules_tests.rs"]
mod tests;

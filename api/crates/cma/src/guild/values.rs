//! The values Guild asks for with a work item, as a result carries them
//! and as Guild finds fault with them. Field names are Guild's
//! `v1.0.0-draft.8`, the first to have them. A result without values is
//! what it was before Guild asked for any.
use super::Problem;
use serde_json::{json, Value};

/// Where Guild names the values of a result it finds fault with. One
/// value is named below it.
const VALUES_AT: &str = "/result/output/values";

/// The result of finished work as Guild takes it.
pub(super) fn result(answer: &str, values: Option<&str>) -> Value {
    let values = values.and_then(|values| serde_json::from_str::<Value>(values).ok());
    match values {
        Some(values) => json!({"result":{"summary":answer,"output":{"values":values}}}),
        None => json!({"result":{"summary":answer}}),
    }
}

/// Whether Guild refused a result for a value in it, or for the lack of
/// one. Only where it found the fault is read, and none of its words.
pub(super) fn refused(problem: &Problem) -> bool {
    let below = |rest: &str| rest.is_empty() || rest.starts_with('/');
    let of_values = |field: &String| field.strip_prefix(VALUES_AT).is_some_and(below);
    problem.code == "invalid_request" && problem.fields.iter().any(of_values)
}

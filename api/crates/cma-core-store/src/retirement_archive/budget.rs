//! Sandbox budget variants and independent account/platform accounting.
use super::{
    budget_rules::{all_budget_shapes_known, budget_census, counter_key, BudgetSupport},
    Result, REFUSED,
};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Database,
};

/// Canonical nonnegative BSON signed seconds and one of the sixteen fixed
/// partitions. Conversion refuses numeric overflow; the anchored grammar
/// rejects signs, leading zeroes, suffixes and future partition layouts.
// formal: core — Encode the signed seconds conversion on the counter key. | BSON | Apply the exact split, segment and BSON integer type. | retirement_archive::budget_rules::counter_key
fn counter_shape(key_field: &str, pattern: &str) -> Document {
    let key = counter_key();
    doc! {
        key_field: {"$regex": pattern},
        "$expr": {"$ne": [{"$convert": {
            "input": {"$arrayElemAt": [{"$split": [
                {"$convert": {"input": key.key_expression, "to": key.string_type, "onError": "", "onNull": ""}},
                key.separator
            ]}, key.seconds_index]},
            "to": key.integer_type, "onError": Bson::Null, "onNull": Bson::Null
        }}, Bson::Null]}
    }
}

// formal: core — Encode the complement of the nine retained budget row shapes. | BSON | Apply each planned shape to its original Mongo predicate. | retirement_archive::budget_rules::budget_census
fn unknown_shape_filter() -> Document {
    let plan = budget_census();
    let key = plan.key_field;
    let utc = plan.utc_seconds;
    let known: Vec<_> = plan
        .shapes
        .iter()
        .map(|shape| {
            let pattern = shape.pattern;
            match shape.support {
                BudgetSupport::Key => doc! {key: {"$regex": pattern}},
                BudgetSupport::AgentField(field) => {
                    doc! {key: {"$regex": pattern}, field: {"$type": "string"}}
                }
                BudgetSupport::SignedCounter => counter_shape(key, pattern),
                // Query $type also matches array elements; stop evidence must be a scalar string.
                BudgetSupport::ScalarStop => doc! {
                    key: {"$regex": pattern},
                    "$expr": {"$eq": [{"$type": "$record"}, "string"]}
                },
                // The period and observation writers use rfc3339_at. These keys
                // contain colons inside timestamps and carry no Sandbox ownership.
                BudgetSupport::PlatformTime => doc! {key: {"$regex": format!(r"{pattern}{utc}\z")}},
                BudgetSupport::CloudObservation => {
                    doc! {key: {"$regex": format!(r"{pattern}{utc}:{utc}\z")}}
                }
            }
        })
        .collect();
    doc! {"$nor": [{"$or": known}]}
}

// formal: core — Refuse the first unknown budget shape in the same session. | MongoDB | Check whether the planned unknown-shape probe returned a row. Also decided by retirement_archive::budget_rules::budget_census. | retirement_archive::budget_rules::all_budget_shapes_known
pub async fn require_known_shapes(db: &Database, session: &mut ClientSession) -> Result<()> {
    let plan = budget_census();
    let unknown_shape_seen = db
        .collection::<Document>(plan.collection)
        .find_one(unknown_shape_filter())
        .projection(doc! {"_id":1})
        .max_time(std::time::Duration::from_secs(plan.timeout_seconds))
        .session(session)
        .await
        .map_err(|_| REFUSED)?
        .is_some();
    all_budget_shapes_known(unknown_shape_seen)
        .then_some(())
        .ok_or(REFUSED)
}

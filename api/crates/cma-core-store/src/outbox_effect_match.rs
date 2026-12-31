//! Exact BSON field comparisons for outbox claim and effect writes.

use mongodb::bson::{doc, Bson, Document};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_effect_match_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum EffectField<'a, T> {
    Missing,
    Literal(&'a T),
}

// Rule — Preserve a present field's exact value and distinguish an absent field from every value.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures effect_field_rule(value, selected)))]
pub fn effect_field<T>(value: Option<&T>) -> EffectField<'_, T> {
    match value {
        Some(value) => EffectField::Literal(value),
        None => EffectField::Missing,
    }
}

// formal: blocked — Encode effect_field as the original Mongo literal or exact missing-type predicate. | outbox_effect_match::outbox_effect_match_preserves_literal_and_roster
pub fn exact_field(path: &str, value: Option<&Bson>) -> Document {
    match effect_field(value) {
        EffectField::Missing => doc! {"$eq": [{"$type": path}, "missing"]},
        EffectField::Literal(stored) => doc! {"$eq": [path, {"$literal": stored.clone()}]},
    }
}

// formal: blocked — Encode the exact input field list in its original order with exact_field. | outbox_effect_match::outbox_effect_match_preserves_literal_and_roster
pub fn restrict_effect(filter: &mut Document, effect: &Document, fields: &[&str]) {
    let expr = filter
        .get_document_mut("$expr")
        .expect("effect CAS uses an expression");
    let clauses = expr
        .get_array_mut("$and")
        .expect("effect CAS uses conjunctive predicates");
    clauses.extend(
        fields
            .iter()
            .map(|field| Bson::Document(exact_field(&format!("${field}"), effect.get(field)))),
    );
}

// formal: blocked — Encode the pending status, exact revision and original claim in BSON using effect_field, then append the complete stored effect roster. | outbox_effect_match::finish_claim_filter_keeps_the_exact_claim_and_roster
pub fn finish_claim_filter(
    debt_key: &str,
    revision: i64,
    effect: &Document,
    fields: &[&str],
) -> Document {
    let pending = cma_types::OutboxStatus::Pending.as_str();
    let mut filter = doc! {
        "_id": debt_key, "status": pending,
        "$expr": {"$and": [
            {"$eq": ["$status", pending]},
            {"$eq": [{"$type": "$claim_revision"}, "long"]},
            {"$eq": ["$claim_revision", revision]},
            exact_field("$claim", effect.get("claim")),
            {"$gt": ["$claim.expires_at_ms", {"$toLong": "$$NOW"}]},
        ]},
    };
    restrict_effect(&mut filter, effect, fields);
    filter
}

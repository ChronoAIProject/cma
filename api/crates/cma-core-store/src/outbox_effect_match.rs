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

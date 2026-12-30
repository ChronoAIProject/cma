use super::BudgetPolicy;
use crate::completeness_contract::{digest, text};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("stored_receipt_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StoredReceipt<'a> {
    pub producer: &'a str,
    pub id: &'a str,
    pub digest: &'a str,
    pub owner: &'a str,
    pub agent: &'a str,
    pub turn_sequence: u64,
    pub runtime_generation: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StoredParent<'a> {
    pub owner: &'a str,
    pub agent: &'a str,
    pub turn_sequence: Option<u64>,
    pub runtime_generation: Option<u64>,
    pub policy: &'a BudgetPolicy,
}

/// Validate the persisted receipt's identity before valuing its token counts.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures certified_units_rule(receipt, parent, result)
))]
pub fn certified_units(receipt: StoredReceipt<'_>, parent: StoredParent<'_>) -> Option<u64> {
    if !text(receipt.producer)
        || !text(receipt.id)
        || !digest(receipt.digest)
        || receipt.owner != parent.owner
        || receipt.agent != parent.agent
        || Some(receipt.turn_sequence) != parent.turn_sequence
        || receipt.runtime_generation == 0
        || Some(receipt.runtime_generation) != parent.runtime_generation
    {
        return None;
    }
    match parent
        .policy
        .value_usage(receipt.input_tokens, receipt.output_tokens)
    {
        Ok(units) if units <= i64::MAX as u64 => Some(units),
        _ => None,
    }
}

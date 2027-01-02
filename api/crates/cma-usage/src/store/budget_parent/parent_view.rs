//! Validate the stored canonical parent before projecting it to readers.
use mongodb::bson::Document;

use super::{TurnRecord, CERTIFICATION_FIELD};
use crate::budget::{
    parent_view_rules::stored_parent_view_is_valid,
    stored_parent_rules::canonical_parent_key,
    BudgetError,
};

// formal: core — Decode the original BSON envelope, then check the returned parent's identity, period and certification. | budget::parent_view_rules::stored_parent_view_is_valid
pub fn read_canonical_parent(
    document: &Document,
    decode: impl FnOnce(&Document) -> Result<TurnRecord, String>,
) -> Result<TurnRecord, BudgetError> {
    let saved = decode(document).map_err(|_| BudgetError::Unavailable)?;
    let key = canonical_parent_key(
        saved.owner.as_str(),
        saved.agent_id.as_str(),
        saved.turn_sequence,
    )
    .ok_or(BudgetError::Unavailable)?;
    if !stored_parent_view_is_valid(
        &key,
        document.get_str("_id").ok(),
        (saved.period_start, saved.period_shard),
        || saved.reservation.policy.validate().is_ok(),
        saved.certification.as_ref(),
        |proof| proof.valid(&saved),
        || {
            document
                .get_document("record")
                .is_ok_and(|record| record.contains_key(CERTIFICATION_FIELD))
        },
    ) {
        return Err(BudgetError::Unavailable);
    }
    Ok(saved)
}

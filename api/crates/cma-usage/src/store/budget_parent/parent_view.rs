//! Validate the stored canonical parent before projecting it to readers.
use mongodb::bson::Document;

use super::{TurnRecord, CERTIFICATION_FIELD};
use crate::budget::{
    stored_parent_rules::{
        accepts_absent_certification, canonical_parent_key, matches_stored_turn_key,
        valid_parent_period,
    },
    BudgetError,
};

// formal: core — Decode the original BSON envelope, then check the returned parent's identity, period and certification. | budget::stored_parent_rules::canonical_parent_key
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
    if !matches_stored_turn_key(&key, document.get_str("_id").ok())
        || saved.reservation.policy.validate().is_err()
        || !valid_parent_period(saved.period_start, saved.period_shard)
        || match &saved.certification {
            Some(proof) => !proof.valid(&saved),
            None => !accepts_absent_certification(
                document
                    .get_document("record")
                    .is_ok_and(|record| record.contains_key(CERTIFICATION_FIELD)),
            ),
        }
    {
        return Err(BudgetError::Unavailable);
    }
    Ok(saved)
}

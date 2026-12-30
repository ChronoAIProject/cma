//! Validate the stored canonical parent before projecting it to readers.
use cma_usage::budget::stored_parent_rules::{
    accepts_absent_certification, canonical_parent_key, matches_stored_turn_key,
    valid_parent_period,
};
use mongodb::bson::Document;

use super::{certification, BudgetError, TurnRecord};

pub(super) fn read(document: &Document) -> Result<TurnRecord, BudgetError> {
    let saved: TurnRecord =
        crate::store::sandbox_mongo::read_record(document).map_err(|_| BudgetError::Unavailable)?;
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
                    .is_ok_and(certification::present),
            ),
        }
    {
        return Err(BudgetError::Unavailable);
    }
    Ok(saved)
}

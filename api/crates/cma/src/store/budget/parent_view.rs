//! Validate the stored canonical parent before projecting it to readers.
use mongodb::bson::Document;

use super::{certification, BudgetError, TurnRecord};

pub(super) fn read(document: &Document) -> Result<TurnRecord, BudgetError> {
    let saved: TurnRecord =
        crate::store::sandbox_mongo::read_record(document).map_err(|_| BudgetError::Unavailable)?;
    let sequence = saved
        .turn_sequence
        .filter(|value| *value > 0)
        .ok_or(BudgetError::Unavailable)?;
    if !certification::valid_id(saved.owner.as_str())
        || !certification::valid_id(saved.agent_id.as_str())
        || document.get_str("_id").ok()
            != Some(format!("turn:{}:{sequence}", saved.agent_id).as_str())
        || saved.reservation.policy.validate().is_err()
        || saved.period_shard.is_some() && saved.period_start.is_none()
        || match &saved.certification {
            Some(proof) => !proof.valid(&saved),
            None => document
                .get_document("record")
                .is_ok_and(certification::present),
        }
    {
        return Err(BudgetError::Unavailable);
    }
    Ok(saved)
}

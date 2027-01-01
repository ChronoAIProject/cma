//! Validate the stored canonical parent before projecting it to readers.
use cma_usage::budget::{
    parent_view_rules::stored_parent_view_is_valid, stored_parent_rules::canonical_parent_key,
};
use mongodb::bson::Document;

use super::{certification, BudgetError, TurnRecord};

// formal: blocked — Require the exact stored parent key, budget policy, period and certification. | cross-crate call | cma-usage proves stored_parent_view_is_valid. BSON supplies the retained record and the presence of a raw certification. | store::budget::inventory::tests::canonical_parent_preserves_legacy_bson_and_refuses_absent_scope
pub(super) fn read(document: &Document) -> Result<TurnRecord, BudgetError> {
    let saved: TurnRecord =
        crate::store::sandbox_mongo::read_record(document).map_err(|_| BudgetError::Unavailable)?;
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
                .is_ok_and(certification::present)
        },
    ) {
        return Err(BudgetError::Unavailable);
    }
    Ok(saved)
}

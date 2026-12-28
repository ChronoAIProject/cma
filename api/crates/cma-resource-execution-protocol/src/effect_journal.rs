use super::EffectJournalV1;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("effect_journal_spec.rs");

// Rule — Reject a high-water mark above the signed ceiling, then reject a count above the mark.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == effect_journal_result_rule(high_water, unresolved_count, mismatch)))]
pub fn validate_effect_journal<E>(
    high_water: u64,
    unresolved_count: u32,
    mismatch: E,
) -> Result<(), E> {
    if high_water > i64::MAX as u64 || (unresolved_count as u64) > high_water {
        return Err(mismatch);
    }
    Ok(())
}

// Rule — Two journals match exactly when their high-water mark, complete digest text and unresolved count all agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures effect_journals_match(received, retained, result)))]
pub fn same_effect_journal(received: &EffectJournalV1, retained: &EffectJournalV1) -> bool {
    let EffectJournalV1 {
        high_water,
        digest,
        unresolved_count,
    } = received;
    let EffectJournalV1 {
        high_water: retained_water,
        digest: retained_digest,
        unresolved_count: retained_count,
    } = retained;
    *high_water == *retained_water
        && digest.as_str() == retained_digest.as_str()
        && *unresolved_count == *retained_count
}

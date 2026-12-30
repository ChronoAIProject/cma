use super::{digest_text, ProtocolError, ProtocolResult};

verus! {
pub open spec fn effect_journal_result_rule<E>(
    high_water: u64, unresolved_count: u32, mismatch: E,
) -> Result<(), E> {
    if (high_water as int) > 9_223_372_036_854_775_807 {
        Err(mismatch)
    } else if (unresolved_count as int) > (high_water as int) {
        Err(mismatch)
    } else {
        Ok(())
    }
}

pub open spec fn effect_journal_validation(
    journal: &EffectJournalV1, result: ProtocolResult<()>,
) -> bool {
    result == if (journal.unresolved_count as int) <= (journal.high_water as int)
        && (journal.high_water as int) <= 9_223_372_036_854_775_807 {
        Ok(())
    } else {
        Err(ProtocolError::EvidenceMismatch)
    }
}

pub open spec fn effect_journals_match(
    received: &EffectJournalV1, retained: &EffectJournalV1, matches: bool,
) -> bool {
    matches == (received.high_water == retained.high_water
        && digest_text(&received.digest) == digest_text(&retained.digest)
        && received.unresolved_count == retained.unresolved_count)
}
}

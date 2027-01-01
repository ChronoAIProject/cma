verus! {

pub open spec fn recorded_effect_confirmed_rule(found: Option<bool>, confirmed: bool) -> bool {
    confirmed == (found == Some(true))
}

#[verifier::prophetic]
pub open spec fn recorded_row_confirmed_rule<T, F: FnOnce(T, T) -> bool>(
    found: Option<T>, recorded: T, same: F, confirmed: bool,
) -> bool {
    match found {
        Some(found) => same.ensures((found, recorded), confirmed),
        None => !confirmed,
    }
}

pub open spec fn commit_readback_time_rule<T>(
    reported: Option<T>, time: Result<T, UntimedCommit>,
) -> bool {
    match time {
        Ok(time) => reported == Some(time),
        Err(_) => reported is None,
    }
}

/// Whether the receipt names this effect.
pub open spec fn receipt_effect_recorded(counts: ReceiptCounts, effect: ReceiptEffect) -> bool {
    match effect {
        ReceiptEffect::Sandbox | ReceiptEffect::Children => true,
        ReceiptEffect::Segment(index) => index < counts.segments,
        ReceiptEffect::Agent(index) => index < counts.agents,
        ReceiptEffect::Log(index) => index < counts.logs,
        ReceiptEffect::Event(index) => index < counts.events,
    }
}

/// The place of one effect in the comparison of its receipt.
pub open spec fn receipt_effect_place(counts: ReceiptCounts, effect: ReceiptEffect) -> int {
    match effect {
        ReceiptEffect::Sandbox => 0,
        ReceiptEffect::Children => 1,
        ReceiptEffect::Segment(index) => 2 + index,
        ReceiptEffect::Agent(index) => 2 + counts.segments + index,
        ReceiptEffect::Log(index) => 2 + counts.segments + counts.agents + index,
        ReceiptEffect::Event(index) => 2 + counts.segments + counts.agents + counts.logs + index,
    }
}

pub open spec fn receipt_effect_total(counts: ReceiptCounts) -> int {
    2 + counts.segments + counts.agents + counts.logs + counts.events
}

pub open spec fn next_receipt_effect_rule(
    counts: ReceiptCounts, done: ReceiptEffect, next: Option<ReceiptEffect>,
) -> bool {
    let place = receipt_effect_place(counts, done) + 1;
    match next {
        Some(effect) => receipt_effect_recorded(counts, effect) && receipt_effect_place(counts, effect) == place,
        None => place == receipt_effect_total(counts),
    }
}

#[verifier::prophetic]
pub open spec fn first_match_rule<T, K, F: Fn(&T, &K) -> bool>(
    records: &[T], wanted: &K, same: F, found: Option<usize>,
) -> bool {
    match found {
        Some(index) => index < records@.len() && same.ensures((&records@[index as int], wanted), true)
            && forall|i: int| 0 <= i < index ==> same.ensures((&#[trigger] records@[i], wanted), false),
        None => forall|i: int| 0 <= i < records@.len() ==> same.ensures((&#[trigger] records@[i], wanted), false),
    }
}

pub open spec fn segmented_change_rule<A, R>(
    known: Option<A>, stored: Option<(R, bool)>, route: SegmentedChangeRoute<A, R>,
) -> bool {
    match route {
        SegmentedChangeRoute::Missing => known is None || stored is None,
        SegmentedChangeRoute::Complete => known is Some && stored is Some && !(stored->0).1,
        SegmentedChangeRoute::Publish(agent, row) => known == Some(agent) && stored == Some((row, true)),
    }
}

pub open spec fn first_publication_rule<T>(replaced: Option<T>, first: bool) -> bool {
    first == (replaced is None)
}

/// A row that was found has one comparison with the recorded one.
#[verifier::prophetic]
pub open spec fn recorded_row_answers<T, F: FnOnce(T, T) -> bool>(found: Option<T>, recorded: T, same: F) -> bool {
    found matches Some(found) ==> crate::rules::answers_one_result_for(same, found, recorded)
}

/// A record has one comparison with the wanted one, as long as no record before it was the wanted one.
#[verifier::prophetic]
pub open spec fn first_match_answers<T, K, F: Fn(&T, &K) -> bool>(records: &[T], wanted: &K, same: F) -> bool {
    forall|i: int| 0 <= i < records@.len()
        && (forall|j: int| 0 <= j < i ==> same.ensures((&#[trigger] records@[j], wanted), false))
        ==> crate::rules::answers_one_result_for(same, &#[trigger] records@[i], wanted)
}

} // verus!

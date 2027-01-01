verus! {

pub open spec fn reopen_history_indexes_rule(plan: [HistoryIndex; 2]) -> bool {
    &&& plan@[0].name@ == "sandbox_reopen_key_v1"@
    &&& (plan@[0].keys@[1].0@, plan@[0].keys@[1].1) == ("retained_reopen_receipt.key_sha256"@, 1)
    &&& plan@[1].name@ == "sandbox_reopen_revision_v1"@
    &&& (plan@[1].keys@[1].0@, plan@[1].keys@[1].1) == ("retained_reopen_receipt.accepted.revision"@, -1i32)
    &&& forall |i: int| 0 <= i < 2 ==> {
        let index = #[trigger] plan@[i];
        &&& (index.keys@[0].0@, index.keys@[0].1) == ("sandbox_id"@, 1)
        &&& index.unique
        &&& index.partial@ == "retained_reopen_receipt"@
    }
}

pub open spec fn reopen_last_sequence_rule(stored: StoredSequence, last: Option<u64>) -> bool {
    match last {
        Some(last) => stored matches StoredSequence::Long(value) && value as int == last as int,
        None => stored matches StoredSequence::Long(value) ==> value < 0,
    }
}

pub open spec fn reopen_event_sequence_rule(stored: StoredSequence, event: u64, sequence: Option<i64>) -> bool {
    match sequence {
        Some(sequence) => stored == StoredSequence::Long(sequence) && sequence as int == event as int,
        None => stored matches StoredSequence::Long(value) ==> value as int != event as int,
    }
}

pub open spec fn reopen_original_reader_rule<T>(suspended: Option<&T>, reader: OriginalReader) -> bool {
    reader is Suspended <==> suspended is Some
}

pub open spec fn reopen_original_check_rule(
    numbered: Option<u64>, pointer: StoredSequence, check: OriginalCheck,
) -> bool {
    match check {
        OriginalCheck::Complete => numbered is Some || pointer is Absent,
        OriginalCheck::Later(event) => numbered is None && event > 0
            && (pointer matches StoredSequence::Long(value) && value as int == event as int),
        OriginalCheck::Invalid => numbered is None
            && (pointer is Other || (pointer matches StoredSequence::Long(value) && value <= 0)),
    }
}

pub open spec fn reopen_later_idle_receipt_rule(
    original: HistoryPosition, source: ReceiptSource, later: HistoryPosition, allowed: bool,
) -> bool {
    allowed <==> (source is Idle && reopen_history_after_rule(original, later, true))
}

pub open spec fn reopen_history_after_rule(
    original: HistoryPosition, observed: HistoryPosition, later: bool,
) -> bool {
    later <==> (observed.expected > original.accepted && observed.key@ != original.key@)
}

pub open spec fn reopen_replay_plan_rule(
    original: Option<HistoryPosition>, latest: Option<HistoryPosition>,
    requested: Option<&str>, plan: Result<ReplayPlan, InvalidHistoryOrder>,
) -> bool {
    let original_match = requested matches Some(key) &&
        (original matches Some(first) && key@ == first.key@);
    let latest_match = requested matches Some(key) &&
        (latest matches Some(receipt) && key@ == receipt.key@);
    &&& (plan is Err) <==> (latest matches Some(receipt)
        && (original matches Some(first) ==> receipt.expected <= first.accepted || receipt.key@ == first.key@))
    &&& plan matches Ok(outcome) ==> {
        &&& outcome.latest_revision == match (latest, original) {
            (Some(receipt), _) => Some(receipt.accepted),
            (None, Some(first)) => Some(first.accepted),
            (None, None) => None,
        }
        &&& (outcome.route is Original) <==> original_match
        &&& (outcome.route is Latest) <==> (!original_match && latest_match)
        &&& (outcome.route is Indexed) <==> (!original_match && !latest_match && requested is Some && latest is Some)
        &&& outcome.route matches ReplayRoute::Indexed { key, after, before } ==> {
            &&& requested == Some(key)
            &&& (original matches Some(first) && after == first.accepted)
            &&& (latest matches Some(receipt) && before == receipt.accepted)
        }
    }
}

pub open spec fn reopen_replay_release_rule<T>(matching: Option<(ReceiptSource, T)>, release: ReplayRelease<T>) -> bool {
    match release {
        ReplayRelease::Nothing => matching is None,
        ReplayRelease::Ready(receipt) => matching matches Some(found) && found.0 is Idle && found.1 == receipt,
        ReplayRelease::AfterPersonalPolicy(receipt) => matching matches Some(found) && found.0 is Suspended && found.1 == receipt,
    }
}

pub open spec fn reopen_intermediate_receipt_rule(
    requested: &str, found: HistoryPosition, original: u64, latest: u64, allowed: bool,
) -> bool {
    allowed <==> (found.key@ == requested@ && original < found.expected && found.accepted < latest)
}

pub open spec fn reopen_history_event_rule(
    event: HistoryEvent, source: ReceiptSource, sandbox: &str, last_seq: u64, accepted_at: &str, allowed: bool,
) -> bool {
    allowed <==> {
        &&& event.sandbox@ == sandbox@
        &&& 1 <= event.sequence <= last_seq
        &&& event.appended_at@ == accepted_at@
        &&& (event.transition matches Some((from, to)) && (from@, to@) == ("failed"@, "reviving"@))
        &&& (source matches ReceiptSource::Suspended { event: named } ==> named == event.sequence)
    }
}

pub open spec fn reopen_history_fence_rule(
    source: ReceiptSource, event: i64, pointer: StoredSequence, admitted: Option<u64>, allowed: bool,
) -> bool {
    !allowed <==> match source {
        ReceiptSource::Idle { numbered } => pointer == StoredSequence::Long(event) && numbered is None,
        ReceiptSource::Suspended { .. } => admitted is Some,
    }
}

/// Only a stored receipt is compared. The comparison then has one answer.
#[verifier::prophetic]
pub open spec fn stored_receipt_answers<'a, T, Equal: Fn(&'a T, &'a T) -> bool>(
    stored: Option<&'a T>, expected: &'a T, equal: Equal,
) -> bool {
    stored matches Some(row) ==> crate::rules::answers_one_result_for(equal, row, expected)
}

#[verifier::prophetic]
pub open spec fn reopen_event_receipt_exact_rule<'a, T, Equal: Fn(&'a T, &'a T) -> bool>(
    stored: Option<&'a T>, expected: &'a T, equal: Equal, exact: bool,
) -> bool {
    match stored {
        Some(row) => equal.ensures((row, expected), exact),
        None => !exact,
    }
}

/// Only the evidence of the receipt's own kind is read. It then has one answer.
#[verifier::prophetic]
pub open spec fn receipt_evidence_answers<I, S, N: FnOnce(&I) -> Option<u64>, E: FnOnce(&S) -> u64>(
    receipt: &Receipt<I, S>, numbered: N, event: E,
) -> bool {
    match *receipt {
        Receipt::Idle(held) => crate::rules::answers_one_result_to(numbered, &held),
        Receipt::Suspended(held) => crate::rules::answers_one_result_to(event, &held),
    }
}

#[verifier::prophetic]
pub open spec fn reopen_receipt_source_rule<I, S, N: FnOnce(&I) -> Option<u64>, E: FnOnce(&S) -> u64>(
    receipt: &Receipt<I, S>, numbered: N, event: E, source: ReceiptSource,
) -> bool {
    match *receipt {
        Receipt::Idle(held) => source matches ReceiptSource::Idle { numbered: fence } && numbered.ensures((&held,), fence),
        Receipt::Suspended(held) => source matches ReceiptSource::Suspended { event: seq } && event.ensures((&held,), seq),
    }
}

/// Only the receipt's own kind is released. It then has one answer.
#[verifier::prophetic]
pub open spec fn receipt_replay_answers<I, S, R, F: FnOnce(I) -> R, G: FnOnce(S) -> R>(
    receipt: Receipt<I, S>, idle: F, suspended: G,
) -> bool {
    match receipt {
        Receipt::Idle(held) => crate::rules::answers_one_result_to(idle, held),
        Receipt::Suspended(held) => crate::rules::answers_one_result_to(suspended, held),
    }
}

#[verifier::prophetic]
pub open spec fn reopen_sourced_receipt_rule<I, S, R, N: FnOnce(&I) -> Option<u64>, E: FnOnce(&S) -> u64, F: FnOnce(I) -> R, G: FnOnce(S) -> R>(
    receipt: Receipt<I, S>, numbered: N, event: E, idle: F, suspended: G, sourced: (ReceiptSource, R),
) -> bool {
    &&& reopen_receipt_source_rule(&receipt, numbered, event, sourced.0)
    &&& match receipt {
        Receipt::Idle(held) => idle.ensures((held,), sourced.1),
        Receipt::Suspended(held) => suspended.ensures((held,), sourced.1),
    }
}

}

use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn log_transcript_row_rule(
    agent: &str, owner: &str, sequence: u64, previous: Option<u64>, head: u64, kind: TranscriptRow, accepted: bool,
) -> bool {
    accepted == (owner@ == agent@ && 0 < sequence <= head && (previous is None || previous->0 < sequence) && !(kind is Other))
}

#[verifier::prophetic]
pub open spec fn log_transcript_opening_answers_once<F: FnOnce() -> bool>(
    first: Option<(u64, TranscriptRow)>, conversation: bool, opened: F,
) -> bool {
    first == Some((1u64, TranscriptRow::Created)) && conversation ==> crate::rules::answers_one_result(opened)
}

#[verifier::prophetic]
pub open spec fn log_transcript_opening_rule<F: FnOnce() -> bool>(
    first: Option<(u64, TranscriptRow)>, conversation: bool, opened: F, complete: bool,
) -> bool {
    if first == Some((1u64, TranscriptRow::Created)) {
        if conversation { opened.ensures((), complete) } else { complete }
    } else {
        !complete
    }
}

pub open spec fn log_transcript_fallback_rule(refusal: RowRefusal, bounded: bool, fallback: bool) -> bool {
    fallback == (refusal is Corrupt || refusal is Conflict || (refusal is Exceeded && bounded))
}

pub open spec fn log_transcript_kind_rule(kind: TranscriptRow, kept: bool) -> bool {
    kept == (kind is Created || kind is Opened || kind is Content)
}

}

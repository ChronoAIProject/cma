verus! {

pub open spec fn title_page_rule(limit: u16, maximum: u16, cursor: Option<&str>, lookahead: Option<i64>) -> bool {
    let valid = 1 <= limit <= maximum && (cursor is Some ==> cursor->0@.len() > 0);
    lookahead == if valid { Some((limit + 1) as i64) } else { None }
}

pub open spec fn attempt_unresolved(attempt: TitleAttempt) -> bool {
    attempt is LegacyUnknown || attempt matches TitleAttempt::Retained(None)
}

pub open spec fn title_candidate_rule(candidate: TitleCandidate, needed: bool) -> bool {
    needed <==> {
        &&& candidate.retry_due || (candidate.attempt matches TitleAttempt::Retained(Some(_)))
        &&& candidate.stored is Some ==> candidate.stored->0 is Fallback && !attempt_unresolved(candidate.attempt)
    }
}

pub open spec fn title_source_rule(segmented: bool, source: TitleSource) -> bool {
    match source {
        TitleSource::Indexed => segmented,
        TitleSource::PrefixThenComplete => !segmented,
    }
}

#[verifier::prophetic]
pub open spec fn title_read_single_answer<'a, A, F: Fn(&'a A, &'a A) -> bool>(
    stored: &'a A, expected: &'a A, same: F,
) -> bool {
    let asked = (stored, expected);
    same.requires(asked) && (same.ensures(asked, true) != same.ensures(asked, false))
}

#[verifier::prophetic]
pub open spec fn title_read_rule<'a, A, F: Fn(&'a A, &'a A) -> bool>(
    expected: &'a A, stored: &'a A, needed_proof: Option<bool>, same: F, read: TitleRead,
) -> bool {
    match read {
        TitleRead::Changed => same.ensures((stored, expected), false),
        TitleRead::ReadComplete => same.ensures((stored, expected), true) && needed_proof == Some(false),
        TitleRead::Read => same.ensures((stored, expected), true) && needed_proof != Some(false),
    }
}

pub open spec fn title_row_rule(
    agent: &str, row_agent: &str, sequence: u64, read: Option<u64>, created: Option<TitleLineage>,
    lineage: TitleLineage, row: TitleRow,
) -> bool {
    let placed = agent@ == row_agent@ && (read is Some ==> sequence == read->0 + 1);
    let exact = created is Some ==> {
        &&& sequence == 1
        &&& created->0.workspace@ == lineage.workspace@
        &&& created->0.worktree@ == lineage.worktree@
    };
    let opened = read == Some(0u64) ==> created is Some;
    match row {
        TitleRow::OutOfSequence => !placed,
        TitleRow::Keep => placed && exact && opened,
        TitleRow::ForeignLineage => placed && !(exact && opened),
    }
}

#[verifier::prophetic]
pub open spec fn title_prefix_single_answer<F: FnOnce() -> bool>(bounded: bool, selected: F) -> bool {
    bounded ==> (selected.requires(()) && (selected.ensures((), true) != selected.ensures((), false)))
}

#[verifier::prophetic]
pub open spec fn title_prefix_gate_rule<F: FnOnce() -> bool>(
    bounded: bool, selected: F, last_sequence: u64, entries: u32, allowed: bool,
) -> bool {
    if allowed {
        bounded && selected.ensures((), true) && entries < last_sequence
    } else {
        !bounded || selected.ensures((), false) || last_sequence <= entries
    }
}

pub open spec fn title_prefix_bytes_rule(read: usize, row: usize, maximum: usize, total: Option<usize>) -> bool {
    match total {
        Some(total) => total == read + row && total <= maximum,
        None => read + row > maximum,
    }
}

pub open spec fn title_prefix_complete_rule(rows: usize, entries: u32, complete: bool) -> bool {
    complete <==> rows == entries
}

pub open spec fn title_failure_rule(failure: StoreFailure, title: TitleFailure) -> bool {
    match title {
        TitleFailure::NotFound => failure is NotFound,
        TitleFailure::Duplicate => failure is Duplicate,
        TitleFailure::SequenceConflict => failure is SequenceConflict,
        TitleFailure::LogCapacity => failure is LogCapacity,
        TitleFailure::InvalidPage => failure is InvalidPage,
        TitleFailure::Corrupt => failure is Corrupt,
        TitleFailure::Unavailable => failure is Other,
    }
}

}

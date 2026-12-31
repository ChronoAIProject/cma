verus! {

pub open spec fn retry_kept_step_rule(read: ProofResult, same_end: bool, step: KeptStep) -> bool {
    match step {
        KeptStep::Answer => (read is Proved && same_end) || read is Refused,
        KeptStep::Moved => read is Proved && !same_end,
        KeptStep::Scan => read is Unproved || read is Corrupt,
    }
}

pub open spec fn retry_scan_reason_rule<C>(full: bool, capacity: C, publication: C, reason: C) -> bool {
    reason == if full { capacity } else { publication }
}

pub open spec fn retry_history_end_rule<S>(same_end: bool, checked: Option<(S, bool)>, end: HistoryEnd<S>) -> bool {
    match end {
        HistoryEnd::Proved(semantic) => same_end && checked == Some((semantic, true)),
        HistoryEnd::Invalid => same_end && (checked matches Some((_, valid)) && !valid),
        HistoryEnd::Moved => !same_end || checked is None,
    }
}

} // verus!

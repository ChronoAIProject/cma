verus! {
pub open spec fn terminal_history_rule<S, C>(trusted: Option<(S, Option<C>)>, history: TerminalHistory<S, C>) -> bool {
    match history {
        TerminalHistory::Trusted(summary, checkpoint) => trusted == Some((summary, Some(checkpoint))),
        TerminalHistory::WithoutCheckpoint => trusted is Some && (trusted->0).1 is None,
        TerminalHistory::Unproved => trusted is None,
    }
}

pub open spec fn retired_row_fence_rule<R>(outcome: PreemptionOutcome, conflict: R, fence: Result<u64, R>) -> bool {
    match outcome {
        PreemptionOutcome::Applied { fence: taken } => fence == Ok::<u64, R>(taken),
        _ => fence == Err::<u64, R>(conflict),
    }
}
}

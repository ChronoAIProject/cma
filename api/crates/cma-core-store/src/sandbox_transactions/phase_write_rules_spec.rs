verus! {

pub open spec fn phase_transient_failure(result: PhaseResult) -> bool {
    ||| result is CommitAborted
    ||| (result matches PhaseResult::StartFailed { transient } && transient)
    ||| (result matches PhaseResult::WriteFailed { transient } && transient)
}

pub open spec fn phase_next_rule(result: PhaseResult, next: PhaseNext) -> bool {
    &&& (next is Commit) == (result is Applied)
    &&& (next is Publish) == (result is Committed)
    &&& (next is ReadBack) == (result is CommitUnknown)
    &&& (next is Answer) == (result is Replayed || result is Refused)
    &&& (next is Retry) == phase_transient_failure(result)
}

pub open spec fn phase_outcome_rule(result: PhaseResult, outcome: MeasuredOutcome) -> bool {
    &&& (outcome is Committed) == (result is Committed)
    &&& (outcome is ConfirmedByReadback) == (result is Replayed)
    &&& (outcome is Refused) == (result is Refused)
    &&& (outcome is Aborted) == phase_transient_failure(result)
}

pub open spec fn abort_awaits_reply_rule(outcome: MeasuredOutcome, waits: bool) -> bool {
    !waits == (outcome is Committed || outcome is Aborted || outcome is Unconfirmed)
}

pub open spec fn acknowledged_outcome_rule(
    outcome: MeasuredOutcome, acknowledged: bool, measured: MeasuredOutcome,
) -> bool {
    &&& acknowledged ==> measured == outcome
    &&& !acknowledged ==> measured is Unconfirmed
}

pub open spec fn readback_outcome_rule(found: bool, measured: MeasuredOutcome) -> bool {
    &&& found == (measured is ConfirmedByReadback)
    &&& !found == (measured is Unconfirmed)
}

#[verifier::prophetic]
pub open spec fn write_result_rule<T, D, F: FnOnce(D) -> bool>(
    written: Result<&Confirmed<T>, Option<D>>, transient: F, result: PhaseResult,
) -> bool {
    match written {
        Ok(confirmed) => {
            &&& (result is Applied) == (confirmed is Applied)
            &&& (result is Replayed) == (confirmed is Replayed)
            &&& (result is Refused) == (confirmed is StaleFence || confirmed is Superseded)
        },
        Err(Some(error)) => result matches PhaseResult::WriteFailed { transient: again }
            && transient.ensures((error,), again),
        Err(None) => result == PhaseResult::WriteFailed { transient: false },
    }
}

/// An error of the driver has one judgement. Nothing else is judged.
#[verifier::prophetic]
pub open spec fn write_result_answers<T, D, F: FnOnce(D) -> bool>(written: Result<&Confirmed<T>, Option<D>>, transient: F) -> bool {
    written matches Err(Some(error)) ==> crate::rules::answers_one_result_to(transient, error)
}

} // verus!

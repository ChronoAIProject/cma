verus! {

pub open spec fn append_absent_rule<R>(stored: bool, answers: AbsentAgent<R>, refusal: R) -> bool {
    refusal == if stored { answers.other_version } else { answers.missing }
}

#[verifier::prophetic]
pub open spec fn append_end_rule<T, C, R, D, F: FnOnce(&D) -> bool>(
    attempted: Attempted<T, C, R, D>, transient: F, end: AppendEnd<T, C, R, D>,
) -> bool {
    match attempted {
        Attempted::Refused(refusal) => end == AppendEnd::<T, C, R, D>::Refuse(refusal),
        Attempted::Failed(error) => {
            ||| end == AppendEnd::<T, C, R, D>::Again(error) && transient.ensures((&error,), true)
            ||| end == AppendEnd::<T, C, R, D>::Unavailable(error) && transient.ensures((&error,), false)
        },
        Attempted::Sent(entry, CommitResolution::Committed, _) => end == AppendEnd::<T, C, R, D>::Stored(entry),
        Attempted::Sent(_, CommitResolution::Retry(error), _) => end == AppendEnd::<T, C, R, D>::Again(error),
        Attempted::Sent(entry, CommitResolution::Unknown(error), Some(at)) => end == AppendEnd::<T, C, R, D>::ReadBack(entry, at, error),
        Attempted::Sent(_, CommitResolution::Unknown(error), None) => end == AppendEnd::<T, C, R, D>::Untimed(error),
        Attempted::Sent(_, CommitResolution::Failed(error), _) => end == AppendEnd::<T, C, R, D>::Unavailable(error),
    }
}

}

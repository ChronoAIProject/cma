verus! {
    pub open spec fn retirement_attempt_rule(
        attempt: usize, start: RetirementTransactionStart, plan: RetirementAttempt,
    ) -> bool {
        match plan {
            RetirementAttempt::Stop => attempt >= 16,
            RetirementAttempt::Run { pause, begin } => {
                &&& attempt < 16
                &&& pause == (attempt != 0)
                &&& begin == (start is Runner)
            },
        }
    }

    /// The base and the jitter window of the short pauses, in microseconds.
    pub open spec fn retirement_short_pause(attempt: usize) -> Option<(int, int)> {
        if attempt == 1 { Some((500, 1_000)) }
        else if attempt == 2 { Some((1_000, 2_000)) }
        else if attempt == 3 { Some((2_000, 3_000)) }
        else if attempt == 4 { Some((3_000, 4_000)) }
        else if attempt == 5 { Some((5_000, 5_000)) }
        else { None }
    }

    pub open spec fn retirement_pause_rule(attempt: usize, seed: u64, pause: RetirementPause) -> bool {
        match retirement_short_pause(attempt) {
            Some((base, window)) => pause matches RetirementPause::Micros(micros)
                && micros as int == base + seed as int % window,
            None => pause matches RetirementPause::Contention(step)
                && step as int == if attempt == 0 { 0 } else { attempt - 3 },
        }
    }

    pub open spec fn retirement_body_retries_rule(transient: bool, outbox: bool, claim: bool, retries: bool) -> bool {
        !retries == (!transient && !outbox && !claim)
    }

    pub open spec fn retirement_failure_step_rule<R>(
        failure: RetirementFailure<R>, attempt: usize, step: RetirementFailureStep<R>,
    ) -> bool {
        match failure {
            RetirementFailure::Start(error) => step == RetirementFailureStep::Refused(error),
            RetirementFailure::Domain(error) => step == RetirementFailureStep::Refused(error),
            RetirementFailure::Driver { error, retryable, aborted } => match step {
                RetirementFailureStep::Again => retryable && attempt < 15 && aborted is Ok,
                RetirementFailureStep::Refused(reported) => if retryable && attempt < 15 {
                    aborted == Err::<(), R>(reported)
                } else {
                    reported == error
                },
            },
        }
    }

    pub open spec fn retirement_commit_step_rule<T, E>(
        resolution: CommitResolution<E>, sealed: T, step: RetirementCommit<T, E>,
    ) -> bool {
        match step {
            RetirementCommit::Sealed(outcome) => resolution is Committed && outcome == sealed,
            RetirementCommit::Again => resolution is Retry,
            RetirementCommit::Confirm(outcome, error) => outcome == sealed && resolution == CommitResolution::Unknown(error),
            RetirementCommit::Unavailable(error) => resolution == CommitResolution::Failed(error),
        }
    }

    pub open spec fn retirement_confirmation_rule<T, R>(
        observed: Result<Option<T>, R>, unconfirmed: R, result: Result<T, R>,
    ) -> bool {
        match result {
            Ok(sealed) => observed == Ok::<Option<T>, R>(Some(sealed)),
            Err(error) => observed == Err::<Option<T>, R>(error)
                || (observed == Ok::<Option<T>, R>(None) && error == unconfirmed),
        }
    }
}

verus! {
    pub open spec fn retirement_source_rule(
        snapshot: Option<(&str, &str)>, owner: &str, sandbox: &str, source: RetirementSource,
    ) -> bool {
        match snapshot {
            None => source is Owner,
            Some((snapshot_owner, snapshot_sandbox)) => {
                &&& !(source is Owner)
                &&& (source is Operator) <==> (snapshot_owner@ == owner@ && snapshot_sandbox@ == sandbox@)
            },
        }
    }

    pub open spec fn wakes_cleanup_rule(kind: SealKind, wakes: bool) -> bool {
        &&& wakes ==> !(kind is Retired)
        &&& !wakes ==> kind is Retired
    }

    pub open spec fn retirement_account_rule(erasing: Option<bool>, account: RetirementAccount) -> bool {
        &&& (account is Open) <==> erasing == Some(false)
        &&& (account is Erasing) <==> erasing == Some(true)
    }

    pub open spec fn claim_confirmation_rule(committed: bool, stored: Option<bool>, confirmation: ClaimConfirmation) -> bool {
        &&& (confirmation is Keep) <==> (!committed || stored == Some(true))
        &&& (confirmation is Read) <==> (committed && stored is None)
    }

    /// Both parts of the request are there, and the attempts get exactly these.
    pub open spec fn starts_with<E>(time: Result<i64, E>, manager: Option<&str>, start: (i64, &str)) -> bool {
        time == Ok::<i64, E>(start.0) && manager == Some(start.1)
    }

    pub open spec fn ordinary_admission_rule<E>(
        time: Result<i64, E>, manager: Option<&str>, no_manager: E, admission: Result<(i64, &str), E>,
    ) -> bool {
        match admission {
            Ok(start) => starts_with(time, manager, start),
            Err(error) => match time {
                Err(invalid) => error == invalid,
                Ok(_) => manager is None && error == no_manager,
            },
        }
    }

    pub open spec fn claimed_admission_rule<O, B, E>(
        time: Result<i64, E>, manager: Option<&str>, admission: Result<(i64, &str), ClaimedEnd<O, B, E>>,
    ) -> bool {
        match admission {
            Ok(start) => starts_with(time, manager, start),
            Err(end) => match time {
                Err(invalid) => end == ClaimedEnd::<O, B, E>::InvalidTime(invalid),
                Ok(_) => manager is None && end is NoManager,
            },
        }
    }

    /// The ordinary path answers for these errors.
    pub open spec fn left_to_the_ordinary_path(observed: AttemptError) -> bool {
        match observed {
            AttemptError::NotFound | AttemptError::Conflict | AttemptError::LifecycleBusy => true,
            AttemptError::InvalidTransaction(text) => text@ == "sandbox cannot transition to retirement"@,
            AttemptError::AccountDeletion | AttemptError::Other => false,
        }
    }

    pub open spec fn failed_attempts_rule<O, B, E>(observed: AttemptError, error: E, end: ClaimedEnd<O, B, E>) -> bool {
        match end {
            ClaimedEnd::Erasing(kept) => observed is AccountDeletion && kept == error,
            ClaimedEnd::Refused => left_to_the_ordinary_path(observed),
            ClaimedEnd::Failed(kept) => {
                &&& !(observed is AccountDeletion) && !left_to_the_ordinary_path(observed)
                &&& kept == error
            },
            _ => false,
        }
    }

    pub open spec fn claimed_retirement_rule<O, B, E>(end: ClaimedEnd<O, B, E>, step: ClaimedStep<O, B, E>) -> bool {
        &&& (end is Committed || end is Erasing) ==> !step.check_account
        &&& !(end is Committed || end is Erasing) ==> step.check_account
        &&& !(end is Committed) ==> step.committed is None
        &&& match end {
            ClaimedEnd::Committed { outcome, encoded } => {
                step.committed == Some(outcome) && step.answer == ClaimedAnswer::<B, E>::Completed(encoded)
            },
            ClaimedEnd::Replayed(encoded) => step.answer == ClaimedAnswer::<B, E>::Completed(encoded),
            ClaimedEnd::FingerprintMismatch => step.answer is FingerprintMismatch,
            ClaimedEnd::NoManager => step.answer is Fallback,
            ClaimedEnd::Fallback => step.answer is Fallback,
            ClaimedEnd::Refused => step.answer is Fallback,
            ClaimedEnd::InvalidTime(error) => step.answer == ClaimedAnswer::<B, E>::Error(error),
            ClaimedEnd::Erasing(error) => step.answer == ClaimedAnswer::<B, E>::Error(error),
            ClaimedEnd::Failed(error) => step.answer == ClaimedAnswer::<B, E>::Error(error),
        }
    }
}

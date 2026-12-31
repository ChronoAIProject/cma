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

verus! {

pub open spec fn rejected_mint_bound_rule(mint: MintedCredential<'_>, bound: bool) -> bool {
    bound == (mint.prepared && mint.state is Unknown
        && mint.sandboxes.0@ == mint.sandboxes.1@ && mint.owners.0@ == mint.owners.1@
        && mint.generations.0 == mint.generations.1 && mint.managed && mint.key_valid)
}

pub open spec fn late_key_free_rule(
    present: bool, stored: Option<&str>, key: &str, free: bool,
) -> bool {
    free == (!present || (stored is Some && stored->0@ == key@))
}

pub open spec fn rejected_mint_custody_rule(
    same: bool, stored: Option<bool>, custody: MintCustody,
) -> bool {
    &&& custody is Unaccepted <==> same && stored == Some(false)
    &&& custody is ReadCredential <==> same && stored is None
}

pub open spec fn late_key_recorded_rule(matched: u64, recorded: bool) -> bool {
    recorded == (matched == 1)
}

pub open spec fn late_key_next_rule<P, E, X>(
    end: LateKeyEnd<P, E, X>, next: LateKeyNext<P, E, X>,
) -> bool {
    match end {
        LateKeyEnd::NoQueue => next is Settled,
        LateKeyEnd::Refused(error) => next == LateKeyNext::<P, E, X>::Refused(error),
        LateKeyEnd::Driver { transient: true, error } => next == LateKeyNext::<P, E, X>::Again(error),
        LateKeyEnd::Driver { transient: false, error } => next == LateKeyNext::<P, E, X>::Unavailable(error),
        LateKeyEnd::Sent { outcome, issuance } => match outcome {
            CommitResolution::Committed => next is Settled,
            CommitResolution::Retry(error) => next == LateKeyNext::<P, E, X>::Again(error),
            CommitResolution::Unknown(error) => next == LateKeyNext::<P, E, X>::Read { error, issuance },
            CommitResolution::Failed(error) => next == LateKeyNext::<P, E, X>::Unavailable(error),
        },
    }
}

}

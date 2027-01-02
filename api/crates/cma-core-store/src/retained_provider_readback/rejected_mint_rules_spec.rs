verus! {

pub open spec fn rejected_mint_bound_rule(mint: MintedCredential<'_>, bound: bool) -> bool {
    bound == (mint.prepared && mint.state is Unknown
        && mint.sandboxes.0@ == mint.sandboxes.1@ && mint.owners.0@ == mint.owners.1@
        && mint.generations.0 == mint.generations.1 && (mint.source is Managed || mint.source is ManagedConnection) && mint.key_valid)
}

pub open spec fn late_key_free_rule(
    present: bool, stored: Option<&str>, key: &str, free: bool,
) -> bool {
    free == (!present || (stored is Some && stored->0@ == key@))
}

pub open spec fn rejected_issuance_matches_rule(
    actual: IssuanceCustody<'_>, expected: IssuanceCustody<'_>, same: bool,
) -> bool {
    let request = match actual.request {
        None => expected.request is None,
        Some((provider, digest)) => expected.request matches Some((other_provider, other_digest))
            && provider@ == other_provider@ && digest@ == other_digest@,
    };
    let authority = match actual.authority {
        None => expected.authority is None,
        Some(left) => expected.authority matches Some(right)
            && left.grant@ =~= right.grant@ && left.scope@ =~= right.scope@
            && left.granted_at_ms == right.granted_at_ms
            && left.token_generation == right.token_generation,
    };
    same == (actual.operation@ == expected.operation@ && actual.sandbox@ == expected.sandbox@
        && actual.owner@ == expected.owner@ && actual.generation == expected.generation
        && request && authority && actual.holder@ == expected.holder@ && actual.fence == expected.fence
        && actual.created_at@ == expected.created_at@ && actual.state == expected.state)
}

pub open spec fn rejected_mint_custody_rule(
    same: bool, stored: Option<bool>, custody: MintCustody,
) -> bool {
    &&& custody is Unaccepted <==> same && (stored matches Some(accepted) && !accepted)
    &&& custody is ReadCredential <==> same && stored is None
}

pub open spec fn late_key_retry_rule(completed_before: usize, limit: usize, next: Option<usize>) -> bool {
    let completed = completed_before as int + 1;
    &&& next is Some <==> completed < limit as int
    &&& next matches Some(attempt) ==> attempt as int == completed
}

pub open spec fn late_key_fallback_rule<E>(unaccepted: bool, handoff_error: E, outcome: Result<E, E>) -> bool {
    outcome == if unaccepted { Ok(handoff_error) } else { Err(handoff_error) }
}

pub open spec fn late_key_stage_rule(matched: u64, queued: Option<bool>, next: LateKeyStage) -> bool {
    &&& next is Queue <==> matched == 1 && queued is None
    &&& next is Staged <==> matched == 1 && (queued matches Some(accepted) && accepted)
}

pub open spec fn late_key_next_rule<P, E, X>(
    end: LateKeyEnd<P, E, X>, next: LateKeyNext<P, E, X>,
) -> bool {
    match end {
        LateKeyEnd::NoQueue => next is Settled,
        LateKeyEnd::Refused(error) => next == LateKeyNext::<P, E, X>::Refused(error),
        LateKeyEnd::Driver { transient, error } =>
            (transient && next == LateKeyNext::<P, E, X>::Again(error))
            || (!transient && next == LateKeyNext::<P, E, X>::Unavailable(error)),
        LateKeyEnd::Sent { outcome, issuance } => match outcome {
            CommitResolution::Committed => next is Settled,
            CommitResolution::Retry(error) => next == LateKeyNext::<P, E, X>::Again(error),
            CommitResolution::Unknown(error) => next == LateKeyNext::<P, E, X>::Read { error, issuance },
            CommitResolution::Failed(error) => next == LateKeyNext::<P, E, X>::Unavailable(error),
        },
    }
}

}

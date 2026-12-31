verus! {

pub open spec fn retirement_credential_admission(
    recovery: &RetirementCredentialRecovery,
    authority: RetirementAuthorityVersion,
    allowed: bool,
) -> bool {
    let same_scope = authority.scope@ =~= recovery.expected_scope@;
    let fresh_consent = authority.granted_at_ms > recovery.newer_than_ms;
    let fresh_authorization = recovery.authorization_updated;
    allowed <==> match (recovery.previous_token_generation, authority.token_generation) {
        (None, None) => same_scope && fresh_consent,
        (Some(_), None) => false,
        (None, Some(_)) => fresh_authorization || (same_scope && fresh_consent),
        (Some(previous), Some(current)) =>
            same_scope && (current > previous
                || (current == previous && (fresh_consent || fresh_authorization))),
    }
}

pub open spec fn retirement_replacement_eligible(
    prior: Option<RetirementAuthorityVersion>,
    authority: RetirementAuthorityVersion,
) -> bool {
    match (prior, authority.token_generation) {
        (Some(previous), Some(current)) => {
            let later = authority.granted_at_ms > previous.granted_at_ms;
            match previous.token_generation {
                None => later,
                Some(old) => {
                    &&& authority.scope@ =~= previous.scope@
                    &&& current >= old
                    &&& (later || (current > old
                        && authority.granted_at_ms == previous.granted_at_ms
                        && authority.grant@ =~= previous.grant@))
                },
            }
        },
        _ => false,
    }
}

pub open spec fn retirement_credential_replacement(
    recovery: RetirementCredentialRecovery,
    authority: RetirementAuthorityVersion,
    result: Option<RetirementCredentialRecovery>,
) -> bool {
    &&& (result is Some) == retirement_replacement_eligible(recovery.admitted, authority)
    &&& result is Some ==> {
        let previous = recovery.admitted->Some_0;
        let next = result->Some_0;
        &&& next.newer_than_ms == previous.granted_at_ms
        &&& next.expected_scope@ =~= authority.scope@
        &&& next.previous_token_generation == previous.token_generation
        &&& !next.authorization_updated
        &&& next.admitted == Some(authority)
    }
}

} // verus!

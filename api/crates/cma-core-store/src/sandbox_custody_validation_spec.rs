verus! {

#[verifier::prophetic]
pub open spec fn purge_observation_ready<F: FnOnce() -> bool>(
    sandbox: &str, observed: &str, has_timeout: bool, blocks: F,
) -> bool {
    has_timeout && sandbox@ == observed@ ==>
        blocks.requires(()) && !(blocks.ensures((), true) && blocks.ensures((), false))
}

#[verifier::prophetic]
pub open spec fn decoded_agent_purge_rule<F: FnOnce() -> bool>(
    sandbox: &str, observed: &str, has_timeout: bool, blocks: F, allowed: bool,
) -> bool {
    let bound = has_timeout && sandbox@ == observed@;
    if bound { blocks.ensures((), !allowed) } else { !allowed }
}

pub open spec fn revive_identity_matches(stored: (&str, &str), expected: (&str, &str)) -> bool {
    (stored.0@, stored.1@) == (expected.0@, expected.1@)
}

#[verifier::prophetic]
pub open spec fn revive_observations_ready<F: Fn(ReviveCredentialCheck) -> bool>(
    stored: (&str, &str), expected: (&str, &str), check: F,
) -> bool {
    revive_identity_matches(stored, expected) ==> {
        &&& forall |part: ReviveCredentialCheck| #[trigger] check.requires((part,))
        &&& forall |part: ReviveCredentialCheck| #[trigger] check.ensures((part,), true)
            ==> !check.ensures((part,), false)
    }
}

#[verifier::prophetic]
pub open spec fn retained_revive_credential_rule<F: Fn(ReviveCredentialCheck) -> bool>(
    stored: (&str, &str), expected: (&str, &str), check: F, allowed: bool,
) -> bool {
    allowed == (revive_identity_matches(stored, expected)
        && check.ensures((ReviveCredentialCheck::SourceIdentity,), true)
        && check.ensures((ReviveCredentialCheck::AuthorityIdentity,), true)
        && check.ensures((ReviveCredentialCheck::SourceMaterial,), true)
        && check.ensures((ReviveCredentialCheck::Connection,), true)
        && check.ensures((ReviveCredentialCheck::NextAuthority,), true))
}

}

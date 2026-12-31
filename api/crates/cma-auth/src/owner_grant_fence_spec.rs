verus! {

pub open spec fn owner_grant_standing_rule<E>(
    standing: Result<bool, E>, result: &Result<bool, E>,
) -> bool {
    match standing {
        Ok(erasing) => *result == Ok(!erasing),
        Err(error) => *result == Err(error),
    }
}

pub open spec fn owner_grant_credential_rule(
    credential: &Option<OwnerGrantCredential>, token: &str,
) -> bool {
    match credential {
        Some(credential) =>
            crate::rules::browser_expiry_rule(credential.remaining_nanos, true)
                && (exists |i: int| 0 <= i < credential.access_token@.len()
                    && !(#[trigger] credential.access_token@[i]).is_whitespace())
                && credential.access_token@ == token@,
        None => false,
    }
}

pub open spec fn owner_grant_open_rule(
    owner: &str, state: &OwnerGrantObservation, token: &str, result: Option<OwnerGrantFence>,
) -> bool {
    let eligible = state.subject@ == owner@ && owner_grant_credential_rule(&state.credential, token);
    match result {
        None => !eligible,
        Some(fence) => eligible
            && fence.owner == owner
            && fence.token == token
            && fence.incarnation == state.incarnation
            && fence.generation == state.generation,
    }
}

pub open spec fn owner_grant_publication_rule<T>(
    fence: &OwnerGrantFence,
    after: Option<&OwnerGrantObservation>,
    observed: Option<T>,
    result: Option<(T, u64)>,
) -> bool {
    let eligible = match after {
        None => false,
        Some(current) => current.subject@ == fence.owner@
            && owner_grant_credential_rule(&current.credential, fence.token)
            && current.incarnation@ == fence.incarnation@
            && current.generation == fence.generation,
    };
    match (observed, result) {
        (Some(provider), Some((version, generation))) =>
            eligible && version == provider && generation == fence.generation,
        (_, None) => !eligible || observed is None,
        _ => false,
    }
}

}

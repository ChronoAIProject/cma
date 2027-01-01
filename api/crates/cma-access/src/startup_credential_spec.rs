verus! {

pub open spec fn startup_credential_key_valid(key: StartupCredentialKey<'_>, now: Option<u64>) -> bool {
    match (key.expires_at, now) {
        (Some(end), Some(instant)) => instant < end,
        (Some(_), None) => true,
        _ => false,
    }
}

pub open spec fn startup_credential_access_rule(
    delivered: bool,
    current: Option<StartupCredentialKey<'_>>,
    pending: Option<StartupCredentialKey<'_>>,
    key_generation: u64,
    now: Option<u64>,
    numbered: Option<u64>,
    live: Option<u64>,
    decision: StartupCredentialAccess,
) -> bool {
    let confirmed = delivered && match current {
        Some(key) => startup_credential_key_valid(key, now),
        None => false,
    };
    let settles = match (current, pending, numbered, live) {
        (Some(current), Some(next), Some(sent), Some(held)) => {
            &&& sent == held
            &&& held > 0
            &&& next.generation == key_generation
            &&& next.generation > current.generation
            &&& next.provider_key_id@ != current.provider_key_id@
            &&& startup_credential_key_valid(next, now)
        },
        _ => false,
    };
    match decision {
        StartupCredentialAccess::Enroll => confirmed && pending is None,
        StartupCredentialAccess::Wait => confirmed && settles,
        StartupCredentialAccess::Refuse => !(confirmed && (settles || pending is None)),
    }
}

}

verus! {

pub open spec fn quota_rule(
    default: u16, override_limit: Option<u16>, public_limit: Option<u16>, result: u16,
) -> bool {
    let configured = if let Some(cap) = override_limit { cap } else { default };
    match public_limit {
        None => result == configured,
        Some(ceiling) => result <= configured && result <= ceiling
            && (result == configured || result == ceiling),
    }
}

pub open spec fn stored_quota_rule(
    stored: SandboxQuotaOverride, default: u16, public_limit: Option<u16>, result: u16,
) -> bool {
    quota_rule(default, stored.limit, public_limit, result)
}

}

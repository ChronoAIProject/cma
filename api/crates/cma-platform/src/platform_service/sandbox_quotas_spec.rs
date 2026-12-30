verus! {

pub open spec fn stored_quota_rule(
    stored: SandboxQuotaOverride, default: u16, public_limit: Option<u16>, result: u16,
) -> bool {
    crate::rules::quota_rule(default, stored.limit, public_limit, result)
}

}

verus! {

pub open spec fn account_share_policy_fence_rule(
    policy: Option<SharePolicyFacts>, root_present: bool, share_revision: u64, plan: SharePolicyFence,
) -> bool {
    match policy {
        None => if root_present { plan is WrongPolicy } else { plan is Standalone },
        Some(row) => {
            let current = row.expected_sandbox && row.expected_owner && row.revision >= share_revision;
            match plan {
                SharePolicyFence::Standalone => false,
                SharePolicyFence::WrongPolicy => !current,
                SharePolicyFence::RevisionUnavailable => current && row.revision as int + 1 > i64::MAX,
                SharePolicyFence::Advance(revision) => current
                    && revision as int == row.revision as int + 1
                    && revision <= i64::MAX as u64,
            }
        }
    }
}

pub open spec fn account_share_redaction_timestamp_rule(
    changed: bool, empty: bool, revoked: bool, observed: Option<u64>, created: Option<u64>,
    revocation: ShareRevocation,
) -> bool {
    let revoke = changed && empty && !revoked;
    let usable_time = observed matches Some(at) && created matches Some(start) && at >= start;
    &&& (revocation is Preserve) == !revoke
    &&& (revocation is AtObservation) == (revoke && usable_time)
    &&& (revocation is AtCreation) == (revoke && !usable_time)
}

}

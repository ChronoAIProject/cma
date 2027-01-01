verus! {

#[verifier::prophetic]
pub open spec fn active_certificate_carry_answers_once<'a, C, F: Fn(&'a C, &'a C) -> bool>(
    enabled: bool, current: ClaimSide<'a, C>, claimed: ClaimSide<'a, C>, equal: F,
) -> bool {
    enabled ==> crate::rules::answers_one_result_for(equal, current.conversation, claimed.conversation)
}

#[verifier::prophetic]
pub open spec fn active_certificate_carry_rule<'a, C, F: Fn(&'a C, &'a C) -> bool>(
    enabled: bool, current: ClaimSide<'a, C>, claimed: ClaimSide<'a, C>, equal: F, carry: Option<CertificateCarry>,
) -> bool {
    match carry {
        Some(plan) => enabled && equal.ensures((current.conversation, claimed.conversation), true)
            && plan == (CertificateCarry { read_revision: current.revision, write_revision: claimed.revision }),
        None => !enabled || equal.ensures((current.conversation, claimed.conversation), false),
    }
}

pub open spec fn active_certificate_readiness_rule(
    enabled: bool, missing_indexes: Option<usize>, next: Readiness,
) -> bool {
    &&& (next is Inspect) == (enabled && missing_indexes is None)
    &&& (next is Migrate) == (enabled && (missing_indexes matches Some(count) && count > 0))
}

pub open spec fn active_certificate_grant_rule(database: &str, grant: CertificateGrant<'_>) -> bool {
    &&& grant.database@ == database@
    &&& grant.collection@ == "agent_log_active_proofs_v1"@
    &&& grant.actions@.len() == 5
    &&& grant.actions@[0]@ == "find"@ && grant.actions@[1]@ == "insert"@
    &&& grant.actions@[2]@ == "update"@ && grant.actions@[3]@ == "remove"@
    &&& grant.actions@[4]@ == "listIndexes"@
}

}

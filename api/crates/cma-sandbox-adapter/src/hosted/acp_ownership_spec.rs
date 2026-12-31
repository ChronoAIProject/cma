verus! {

pub open spec fn captured_acp_owner_rule(current: Option<bool>, allowed: bool) -> bool {
    allowed == (current is None || current->Some_0)
}

pub open spec fn captured_revocation_plan_rule<F>(
    revoked: Option<F>,
    plan: CapturedRevocation<F>,
) -> bool {
    match plan {
        CapturedRevocation::Legacy => revoked is None,
        CapturedRevocation::Captured(original) => revoked == Some(original),
    }
}

}

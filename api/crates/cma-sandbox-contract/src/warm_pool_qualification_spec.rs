verus! {

pub open spec fn claim_created_plan_rule(claim: CreatedClaim<'_>, installed: bool, plan: Option<CreatedClaim<'_>>) -> bool {
    &&& (plan.is_some() <==> installed)
    &&& (plan.is_some() ==> plan.unwrap() == claim)
}

}

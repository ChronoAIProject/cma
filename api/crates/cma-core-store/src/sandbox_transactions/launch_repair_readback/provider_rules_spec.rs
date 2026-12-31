verus! {
    pub open spec fn launch_claim_identity_rule(
        current_generation: Option<u64>, claim_generation: u64,
        claim: &LaunchClaimIdentity<'_>, authority: &LaunchClaimIdentity<'_>,
        resource_version: &str, valid: bool,
    ) -> bool {
        valid <==> {
            &&& current_generation == Some(claim_generation)
            &&& claim.name@ == authority.name@
            &&& claim.uid@ == authority.uid@
            &&& (claim.sandbox is None <==> authority.sandbox is None)
            &&& (claim.sandbox matches Some(sandbox) ==>
                (authority.sandbox matches Some(retained) && sandbox@ == retained@))
            &&& cma_runtime_wire::nonblank_text_rule(claim.uid@, true)
            &&& cma_runtime_wire::nonblank_text_rule(resource_version@, true)
        }
    }

    pub open spec fn launch_controller_identity_rule(
        expected: &str, stored: &str, claim: Option<(&str, &str)>,
        previous: Option<(&str, &str)>, controller: Option<(&str, &str)>, valid: bool,
    ) -> bool {
        valid <==> {
            &&& expected@ == stored@
            &&& (previous matches Some((uid, version)) ==>
                (claim matches Some((current_uid, current_version))
                    && current_uid@ == uid@ && current_version@ == version@))
            &&& (controller matches Some((uid, version)) ==>
                (cma_runtime_wire::nonblank_text_rule(uid@, true)
                    && cma_runtime_wire::nonblank_text_rule(version@, true)))
        }
    }
}

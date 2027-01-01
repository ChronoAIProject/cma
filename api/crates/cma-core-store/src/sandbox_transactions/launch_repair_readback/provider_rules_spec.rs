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

    pub open spec fn launch_authority_rule<Authority, Claim>(
        authority: Option<Authority>, native_pool: bool, claim: Option<Claim>,
        route: LaunchAuthority<Authority, Claim>,
    ) -> bool {
        &&& ((route is Unclaimed) <==> (authority is None && !native_pool))
        &&& ((route is Claimed) <==> (authority is Some && claim is Some))
        &&& (route matches LaunchAuthority::Claimed(retained, held) ==>
            authority == Some(retained) && claim == Some(held))
    }

    pub open spec fn launch_controller_rule(
        previous: LaunchPreviousTarget, route: LaunchController,
    ) -> bool {
        &&& ((route is Unset) <==> (previous is Absent))
        &&& ((route is Corrupt) <==> (previous is Malformed))
        &&& ((route is Retained) <==>
            (previous matches LaunchPreviousTarget::Allocation { same_custody } && same_custody))
    }

    #[verifier::prophetic]
    pub open spec fn launch_claim_retained_rule<R, F: FnOnce(&R, &R) -> bool>(
        requests: (&R, &R), same_request: F, current_generation: Option<u64>, claim_generation: u64,
        claim: &LaunchClaimIdentity<'_>, authority: &LaunchClaimIdentity<'_>,
        resource_version: &str, retained: bool,
    ) -> bool {
        exists |same: bool| #[trigger] same_request.ensures((requests.0, requests.1), same)
            && retained == (same && launch_claim_identity_rule(
                current_generation, claim_generation, claim, authority, resource_version, true))
    }

}

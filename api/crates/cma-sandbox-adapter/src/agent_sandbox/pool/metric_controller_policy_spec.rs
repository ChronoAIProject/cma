verus! {
    pub open spec fn controller_route_rule(
        owner_count: usize, controller: Option<bool>, version: &str, kind: &str, route: ControllerRoute,
    ) -> bool {
        let owner = owner_count == 1 && controller == Some(true) && version@ == NATIVE_POOL_API_VERSION@;
        let pool = kind@ == "SandboxWarmPool"@;
        let claim = kind@ == "SandboxClaim"@;
        match route {
            ControllerRoute::Missing => !owner,
            ControllerRoute::WarmPool => owner && pool,
            ControllerRoute::Claim => owner && claim,
            ControllerRoute::Unsupported => owner && !pool && !claim,
        }
    }

    pub open spec fn controller_text(value: Option<&str>) -> Option<Seq<char>> {
        match value {
            Some(text) => Some(text@),
            None => None,
        }
    }

    pub open spec fn controller_identity_rule(
        observed: ControllerIdentity<'_>, expected: ControllerIdentity<'_>,
        unassigned: bool, has_sandbox: bool, has_home: bool, accepted: bool,
    ) -> bool {
        accepted <==> {
            &&& controller_text(observed.member_namespace) == controller_text(expected.member_namespace)
            &&& controller_text(observed.parent_namespace) == controller_text(expected.parent_namespace)
            &&& controller_text(observed.uid) == controller_text(expected.uid)
            &&& controller_text(observed.deployment) == controller_text(expected.deployment)
            &&& (unassigned ==> !has_sandbox && !has_home)
        }
    }
}

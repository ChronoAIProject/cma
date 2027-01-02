verus! {

pub open spec fn startup_scope_rule(scope: &ClaimScope<'_>, protocol: u32, unclaimed: &str, admitted: bool) -> bool {
    admitted <==> {
        &&& scope.placed
        &&& scope.protocol == protocol
        &&& scope.member@ != ""@
        &&& scope.member@ != unclaimed@
        &&& scope.local is Some ==> scope.local->Some_0@ == scope.member@
    }
}

}

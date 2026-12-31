verus! {

pub open spec fn service_access_floor_rule(scope: Option<u64>, last_grant: Option<u64>, result: u64) -> bool {
    &&& scope is Some ==> result == scope->Some_0
    &&& scope is None && last_grant is Some ==> result == last_grant->Some_0
    &&& scope is None && last_grant is None ==> result == 0
}

}

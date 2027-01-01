verus! {

pub open spec fn pool_claim_guard_enabled_rule(enabled: bool, native_vct: bool, result: bool) -> bool {
    result <==> enabled && native_vct
}

pub open spec fn pool_claim_guard_owned_pod_rule<T>(owned: bool, observed: T, result: Option<T>) -> bool {
    (owned ==> result == Some(observed)) && (!owned ==> result.is_none())
}

}

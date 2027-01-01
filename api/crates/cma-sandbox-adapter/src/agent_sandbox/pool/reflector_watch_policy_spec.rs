verus! {

pub open spec fn reflector_remove_evict_rule(remembered: usize, already_present: bool, result: bool) -> bool {
    result <==> 256 <= remembered && !already_present
}

pub open spec fn reflector_backoff_rule(previous_ms: u64, result: u64) -> bool {
    &&& result <= 10_000
    &&& result <= previous_ms as int * 2
    &&& result == 10_000 || result == previous_ms as int * 2
}

pub open spec fn reflector_resource_version_expired_rule(code: u16, result: bool) -> bool {
    result <==> code == 410
}

pub open spec fn reflector_accept_watch_version_rule(observed: Option<&str>, result: Option<&str>) -> bool {
    result == if observed.is_some() && observed.unwrap()@.len() > 0 { observed } else { None }
}

pub open spec fn reflector_pool_scope_rule(namespace: &str, deployment: &str, observed_namespace: Option<&str>, observed_deployment: Option<&str>, result: bool) -> bool {
    result <==> observed_namespace.is_some() && observed_namespace.unwrap()@ == namespace@
        && observed_deployment.is_some() && observed_deployment.unwrap()@ == deployment@
}

pub open spec fn reflector_removal_rule<T>(present: bool, prior_uid: Option<Option<T>>, result: RemovalWitness<T>) -> bool {
    match result {
        RemovalWitness::Clear => present,
        RemovalWitness::Record(uid) => !present && prior_uid == Some(Some(uid)),
        RemovalWitness::RecordMissingUid => !present && prior_uid == Some(None),
        RemovalWitness::Keep => !present && prior_uid.is_none(),
    }
}

}

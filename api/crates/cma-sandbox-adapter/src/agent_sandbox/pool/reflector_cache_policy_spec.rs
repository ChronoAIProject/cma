verus! {

pub open spec fn reflector_cache_live_rule(pool_deleting: bool, template_deleting: bool, result: bool) -> bool {
    result <==> !(pool_deleting || template_deleting)
}

pub open spec fn reflector_cache_synced_rule(pools: bool, templates: bool, policies: bool, result: bool) -> bool {
    !result <==> !pools || !templates || !policies
}

pub open spec fn reflector_cache_absence_rule(synced: bool, present: bool, result: bool) -> bool {
    result <==> synced && !present
}

pub open spec fn reflector_cache_deleting_uid_rule(observed: Option<&str>, expected: Option<&str>, result: bool) -> bool {
    result <==> observed.is_some() && (!expected.is_some() || observed.unwrap()@ == expected.unwrap()@)
}

pub open spec fn reflector_cache_removed_uid_rule(present: bool, observed: Option<&str>, expected: Option<&str>, result: bool) -> bool {
    result <==> !present && observed.is_some() && expected.is_some() && observed.unwrap()@ == expected.unwrap()@
}

pub open spec fn reflector_cache_ready_spare_rule(observed: bool, desired: u32, ready: u32, result: bool) -> bool {
    !result <==> !observed || desired == 0 || ready == 0
}

pub open spec fn reflector_restart_destination_rule(kind: WatchKind, result: (usize, &str)) -> bool {
    &&& (kind is WarmPool ==> result.0 == 0 && result.1@ == "sandboxwarmpool"@)
    &&& (kind is Template ==> result.0 == 1 && result.1@ == "sandboxtemplate"@)
    &&& (kind is NetworkPolicy ==> result.0 == 2 && result.1@ == "networkpolicy"@)
}

pub open spec fn reflector_synced_lookup_rule<T>(synced: bool, observed: Option<T>, result: Option<Option<T>>) -> bool {
    result == if synced { Some(observed) } else { None }
}

}

use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn file_read_marker_rule(result: (&str, &str)) -> bool {
    result.0@ == "x-cma-file-owner-handoff"@ && result.1@ == "1"@
}

pub open spec fn read_route_rule(method: &str, operation: Option<&str>, result: bool) -> bool {
    result <==> operation is Some && (method@ == "GET"@ || method@ == "HEAD"@)
        && (operation->Some_0@ == "files/tree"@ || operation->Some_0@ == "files/content"@
            || operation->Some_0@ == "files/download"@)
}

pub open spec fn destination_changed_rule(reason: &str, authority: Option<&str>, result: bool) -> bool {
    result <==> reason@ == "owner_missing"@ || reason@ == "owner_member_unavailable"@
        || (reason@ == "authority_changed"@ && authority is Some && (
             authority->Some_0@ == "lease_deadline"@ || authority->Some_0@ == "local_authority_unavailable"@
             || authority->Some_0@ == "resolved_authority_current"@ || authority->Some_0@ == "resolved_owner_token"@))
}

pub open spec fn can_consider_handoff_rule(read: bool, bytes: Option<u64>, proofs: usize, result: bool) -> bool {
    result <==> read && bytes is Some && bytes->Some_0 == 0 && proofs == 1
}

pub open spec fn confirms_handoff_rule(reports: bool, agent: &str, owner: &str, instance: &str, receiver: &str, protocol: u32, current: u32, result: bool) -> bool {
    result <==> reports && agent@ == owner@ && instance@ == receiver@ && protocol == current
}

pub open spec fn reported_handoff_rule(first: Option<&str>, number: usize, result: bool) -> bool {
    result <==> first is Some && first->Some_0@ == "1"@ && number == 1
}

pub open spec fn read_scope_rule(retry: bool, result: bool) -> bool {
    result <==> retry
}
}

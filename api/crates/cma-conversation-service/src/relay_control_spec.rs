use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn ready_membership_rule(path: &str, ready: bool, result: bool) -> bool {
    result <==> (!ready && path@ == "/ready"@)
}

pub open spec fn drain_path_rule(path: &str, result: bool) -> bool {
    result <==> (path@ == "/internal/agent-manager/v1/drain"@)
}

pub open spec fn admit_drain_request_rule(method: &str, loopback: bool, count: usize, result: bool) -> bool {
    result <==> (loopback && count == 1 && method@ == "POST"@)
}

pub open spec fn exact_drain_custody_rule(sender: &str, agent: &str, instance: &str, epoch: u64, protocol: u32, current: u32, result: bool) -> bool {
    result <==> (epoch == 0 && protocol == current && sender@ == "prestop"@ && agent@ == "manager-drain"@ && instance@ == "prestop"@)
}

pub open spec fn drain_client_status_rule(status: u16, result: bool) -> bool {
    result <==> (status == 204)
}

pub open spec fn drain_completion_rule(completed: bool, result: u16) -> bool {
    (completed ==> result == 204) && (!completed ==> result == 503)
}

pub open spec fn drain_scope_rule<T>(admission: Option<T>, fallback: T, result: T) -> bool {
    (admission is Some ==> result == admission->Some_0) && (admission is None ==> result == fallback)
}
}

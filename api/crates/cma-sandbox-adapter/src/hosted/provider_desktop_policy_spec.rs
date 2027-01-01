verus! {

pub open spec fn desktop_boot_matches(left: Option<&str>, right: Option<&str>) -> bool {
    match (left,right) { (Some(a),Some(b)) => a@ == b@, (None,None) => true, _ => false }
}

pub open spec fn desktop_session_matches(left: DesktopSessionRef<'_>, right: DesktopSessionRef<'_>) -> bool {
    left.sandbox@ == right.sandbox@ && left.runtime@ == right.runtime@ && left.session@ == right.session@
        && desktop_boot_matches(left.boot,right.boot) && left.epoch == right.epoch
}

pub open spec fn desktop_challenge_room_rule(initial: bool, count: usize, duplicate: bool, result: bool) -> bool {
    result <==> count < (if initial { 128usize } else { 16usize }) && !duplicate
}

pub open spec fn desktop_challenge_duration_rule(duration_ms: u64, result: bool) -> bool {
    result <==> duration_ms == 10_000
}

pub open spec fn desktop_same_session_rule(left: DesktopSessionRef<'_>, right: DesktopSessionRef<'_>, result: bool) -> bool {
    result <==> desktop_session_matches(left,right)
}

pub open spec fn desktop_renewal_allowed_rule(retired: bool, left: DesktopSessionRef<'_>, right: DesktopSessionRef<'_>, held: (i64,i64), offered: (i64,i64), result: bool) -> bool {
    result <==> !retired && desktop_session_matches(left,right) && offered.0 >= held.0 && offered.1 >= held.1
}

pub open spec fn desktop_pending_matches_rule(challenge: (&str,u64), observed: (&str,u64), runtime: &str, captured: &str, owner_runtime: &str, sandbox: Option<&str>, owner_sandbox: &str, result: bool) -> bool {
    result <==> challenge.0@ == observed.0@ && challenge.1 == observed.1 && runtime@ == captured@ && runtime@ == owner_runtime@ && sandbox is Some && sandbox->0@ == owner_sandbox@
}

pub open spec fn desktop_boot_route_rule(status: Option<&str>, expected: Option<&str>, observed: Option<Option<&str>>, result: DesktopBootRoute) -> bool {
    let ready = status is Some && status->0@ == "ready"@;
    let exact = expected is Some && observed is Some && observed->0 is Some && expected->0@ == observed->0->0@;
    &&& (result is Ready) == (ready && (expected is None || exact))
    &&& (result is ProveLegacy) == (ready && expected is Some && observed is None)
    &&& (result is Refuse) == (!ready || expected is Some && observed is Some && !exact)
}

pub open spec fn desktop_ready_route_rule(observed: Option<Option<&str>>, result: DesktopReadyRoute) -> bool {
    let value = observed is Some && observed->0 is Some;
    let ready = value && observed->0->0@ == "ready"@;
    let starting = value && (observed->0->0@ == "starting"@ || observed->0->0@ == "restarting"@);
    let failed = value && observed->0->0@ == "failed"@;
    &&& (result is Ready) == (observed is None || ready)
    &&& (result is Starting) == starting
    &&& (result is Failed) == failed
    &&& (result is Refuse) == (observed is Some && !ready && !starting && !failed)
}

pub open spec fn desktop_http_refusal_rule(state: Option<&str>, challenge: bool, result: DesktopReadyRoute) -> bool {
    let failed = state is Some && state->0@ == "failed"@;
    let starting = state is Some && state->0@ == "starting"@ && challenge;
    &&& (result is Failed) == failed
    &&& (result is Starting) == starting
    &&& (result is Refuse) == (!failed && !starting)
    &&& !(result is Ready)
}

pub open spec fn desktop_handshake_failed_rule(status: Option<u16>, failed_header: bool, result: bool) -> bool {
    result <==> status == Some(503) && failed_header
}

pub open spec fn desktop_diagnostic_body_allowed_rule(length: usize, result: bool) -> bool {
    result <==> length <= 1024
}

pub open spec fn desktop_diagnostic_code_rule(code: Option<&str>, result: Option<&'static str>) -> bool {
    let available = code is Some && code->0@ == "desktop_unavailable"@;
    let stale = code is Some && code->0@ == "desktop_ownership_stale"@;
    let ownership = code is Some && code->0@ == "desktop_ownership_unavailable"@;
    match result {
        Some(value) => (available && value@ == "desktop_unavailable"@) || (stale && value@ == "desktop_ownership_stale"@) || (ownership && value@ == "desktop_ownership_unavailable"@),
        None => !available && !stale && !ownership,
    }
}

pub open spec fn desktop_native_pod_ready_rule(container: Option<&str>, restarts: Option<i32>, result: bool) -> bool {
    result <==> container is Some && container->0@.len() > 0 && restarts is Some && restarts->0 >= 0
}

pub open spec fn desktop_revocation_released_rule(result: Option<bool>, allowed: bool) -> bool {
    allowed <==> result == Some(true)
}

pub open spec fn desktop_challenge_matches_rule(held: (&str,u64), observed: (&str,u64), result: bool) -> bool {
    result <==> held.0@ == observed.0@ && held.1 == observed.1
}

pub open spec fn desktop_live_observation_rule(retired: bool, deadline_live: Option<bool>, result: bool) -> bool {
    result <==> !retired && deadline_live == Some(true)
}

}

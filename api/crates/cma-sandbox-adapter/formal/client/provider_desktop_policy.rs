use cma_sandbox_adapter::hosted_provider_desktop_policy::*;
use vstd::prelude::*;

verus! {

pub fn desktop_challenge_room_client() {
    let last = desktop_challenge_room(true,127,false); let max = desktop_challenge_room(true,128,false);
    let renewal = desktop_challenge_room(false,16,false); let duplicate = desktop_challenge_room(false,0,true);
    assert(last && !max && !renewal && !duplicate); // checks desktop_challenge_room_rule with provider_desktop_policy::desktop_challenge_room_client in provider_desktop_policy::original_desktop_authority_rules
}

pub fn desktop_challenge_duration_client() {
    let exact = desktop_challenge_duration(10_000); let short = desktop_challenge_duration(9999); let long = desktop_challenge_duration(10001);
    assert(exact && !short && !long); // checks desktop_challenge_duration_rule with provider_desktop_policy::desktop_challenge_duration_client in provider_desktop_policy::original_desktop_authority_rules
}

pub fn desktop_same_session_client() {
    let a = DesktopSessionRef { sandbox:"s",runtime:"r",session:"c",boot:Some("b"),epoch:7 };
    let b = DesktopSessionRef { epoch:8, ..a };
    let exact = desktop_same_session(a,a); let wrong = desktop_same_session(a,b);
    assert(exact && !wrong); // checks desktop_same_session_rule with provider_desktop_policy::desktop_same_session_client in provider_desktop_policy::original_desktop_authority_rules
}

pub fn desktop_renewal_allowed_client() {
    let owner = DesktopSessionRef { sandbox:"s",runtime:"r",session:"c",boot:None,epoch:7 };
    let good = desktop_renewal_allowed(false,owner,owner,(5,10),(5,10));
    let earlier = desktop_renewal_allowed(false,owner,owner,(5,10),(4,10));
    let retired = desktop_renewal_allowed(true,owner,owner,(5,10),(6,11));
    assert(good && !earlier && !retired); // checks desktop_renewal_allowed_rule with provider_desktop_policy::desktop_renewal_allowed_client in provider_desktop_policy::original_desktop_authority_rules
}

pub fn desktop_pending_matches_client() {
    let good = desktop_pending_matches(("n",10000),("n",10000),"r","r","r",Some("s"),"s");
    let duration = desktop_pending_matches(("n",10000),("n",9999),"r","r","r",Some("s"),"s");
    let absent = desktop_pending_matches(("n",10000),("n",10000),"r","r","r",None,"s");
    assert(good && !duration && !absent); // checks desktop_pending_matches_rule with provider_desktop_policy::desktop_pending_matches_client in provider_desktop_policy::original_desktop_authority_rules
}

pub fn desktop_boot_route_client() {
    let legacy = desktop_boot_route(Some("ready"),Some("b"),None);
    let exact = desktop_boot_route(Some("ready"),Some("b"),Some(Some("b")));
    let malformed = desktop_boot_route(Some("ready"),Some("b"),Some(None));
    let refused = desktop_boot_route(None,None,None);
    assert(legacy is ProveLegacy && exact is Ready && malformed is Refuse && refused is Refuse); // checks desktop_boot_route_rule with provider_desktop_policy::desktop_boot_route_client in provider_desktop_policy::original_desktop_authority_rules
}

pub fn desktop_ready_route_client() {
    let missing = desktop_ready_route(None); let malformed = desktop_ready_route(Some(None));
    let start = desktop_ready_route(Some(Some("restarting"))); let failed = desktop_ready_route(Some(Some("failed")));
    assert(missing is Ready && malformed is Refuse && start is Starting && failed is Failed); // checks desktop_ready_route_rule with provider_desktop_policy::desktop_ready_route_client in provider_desktop_policy::original_desktop_authority_rules
}

pub fn desktop_http_refusal_client() {
    let failed = desktop_http_refusal(Some("failed"),false); let starting = desktop_http_refusal(Some("starting"),true);
    let ordinary = desktop_http_refusal(Some("starting"),false);
    assert(failed is Failed && starting is Starting && ordinary is Refuse); // checks desktop_http_refusal_rule with provider_desktop_policy::desktop_http_refusal_client in provider_desktop_policy::original_desktop_authority_rules
}

pub fn desktop_handshake_failed_client() {
    let exact = desktop_handshake_failed(Some(503),true); let wrong = desktop_handshake_failed(Some(404),true);
    let absent = desktop_handshake_failed(Some(503),false);
    assert(exact && !wrong && !absent); // checks desktop_handshake_failed_rule with provider_desktop_policy::desktop_handshake_failed_client in provider_desktop_policy::original_desktop_authority_rules
}

pub fn desktop_diagnostic_body_allowed_client() {
    let max = desktop_diagnostic_body_allowed(1024); let excess = desktop_diagnostic_body_allowed(1025);
    assert(max && !excess); // checks desktop_diagnostic_body_allowed_rule with provider_desktop_policy::desktop_diagnostic_body_allowed_client in provider_desktop_policy::original_desktop_authority_rules
}

pub fn desktop_diagnostic_code_client() {
    let known = desktop_diagnostic_code(Some("desktop_unavailable")); let wrong = desktop_diagnostic_code(None);
    assert(known is Some && known->0@ == "desktop_unavailable"@ && wrong is None); // checks desktop_diagnostic_code_rule with provider_desktop_policy::desktop_diagnostic_code_client in provider_desktop_policy::original_desktop_authority_rules
}

pub fn desktop_native_pod_ready_client() {
    proof { reveal_strlit("id"); reveal_strlit(""); }
    let good = desktop_native_pod_ready(Some("id"),Some(0)); let empty = desktop_native_pod_ready(Some(""),Some(0));
    let no_count = desktop_native_pod_ready(Some("id"),None); let negative = desktop_native_pod_ready(Some("id"),Some(-1));
    assert(good && !empty && !no_count && !negative); // checks desktop_native_pod_ready_rule with provider_desktop_policy::desktop_native_pod_ready_client in provider_desktop_policy::original_desktop_authority_rules
}

pub fn desktop_revocation_released_client() {
    let released = desktop_revocation_released(Some(true)); let failed = desktop_revocation_released(Some(false)); let timed = desktop_revocation_released(None);
    assert(released && !failed && !timed); // checks desktop_revocation_released_rule with provider_desktop_policy::desktop_revocation_released_client in provider_desktop_policy::original_desktop_authority_rules
}

pub fn desktop_challenge_matches_client() {
    let equal = desktop_challenge_matches(("n",10000),("n",10000));
    let shorter = desktop_challenge_matches(("n",10000),("n",9999));
    assert(equal && !shorter); // checks desktop_challenge_matches_rule with provider_desktop_policy::desktop_challenge_matches_client in provider_desktop_policy::original_desktop_authority_rules
}

pub fn desktop_live_observation_client() {
    let live = desktop_live_observation(false,Some(true)); let expired = desktop_live_observation(false,Some(false));
    let retired = desktop_live_observation(true,Some(true)); let missing = desktop_live_observation(false,None);
    assert(live && !expired && !retired && !missing); // checks desktop_live_observation_rule with provider_desktop_policy::desktop_live_observation_client in provider_desktop_policy::original_desktop_authority_rules
}

}

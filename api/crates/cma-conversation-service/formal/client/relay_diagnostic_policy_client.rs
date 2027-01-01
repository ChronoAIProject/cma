use cma_conversation_service::file_write::same_fragment;
use cma_conversation_service::relay_diagnostic_policy::{
    diagnostic_authorization, diagnostic_file_label, diagnostic_live_id, diagnostic_peer_surface,
    diagnostic_request_version, internal_diagnostic_surface, peer_write_operation,
    public_diagnostic_surface, relay_diagnostic_target, relay_recovery_outcome, DiagnosticSurface,
    InternalDiagnostic,
};
use vstd::prelude::*;

verus! {

pub fn check_relay_recovery_outcome(received: u16) {
    proof {
        reveal_strlit("started");
        reveal_strlit("recovered");
        reveal_strlit("refused");
    }
    let start = relay_recovery_outcome(None);
    let boundary = relay_recovery_outcome(Some(299));
    let refusal = relay_recovery_outcome(Some(300));
    assert(start@ == "started"@ && boundary@ == "recovered"@ && refusal@ == "refused"@); // checks relay_recovery_outcome_rule with relay_diagnostic_policy_client::check_relay_recovery_outcome in relay_diagnostic_policy::reports_absent_status_and_the_complete_success_range
    let observed = relay_recovery_outcome(Some(received));
    assert(observed@ == "recovered"@ <==> 200 <= received < 300);
}


pub fn check_relay_diagnostic_target(id: u64, status: u16) {
    let core_control = relay_diagnostic_target::<u64>(DiagnosticSurface::PeerControl, 503);
    let quiet_control = relay_diagnostic_target::<u64>(DiagnosticSurface::PeerControl, 429);
    assert(core_control == Some(DiagnosticSurface::PeerControl) && quiet_control is None); // checks relay_diagnostic_target_rule with relay_diagnostic_policy_client::check_relay_diagnostic_target in relay_diagnostic_policy::records_the_exact_surface_and_only_503_for_three_surfaces
    let peer = relay_diagnostic_target(DiagnosticSurface::PeerLive(id), status);
    assert(peer == Some(DiagnosticSurface::PeerLive(id)));
    let settings = relay_diagnostic_target::<u64>(DiagnosticSurface::Settings, status);
    let skills = relay_diagnostic_target::<u64>(DiagnosticSurface::Skills, status);
    assert((settings is Some) <==> status == 503);
    assert((skills is Some) <==> status == 503);
}


pub fn check_public_diagnostic_surface() {
    proof { reveal_strlit("GET"); reveal_strlit("HEAD"); reveal_strlit("environment"); }
    let environment = public_diagnostic_surface::<u64>("GET", Some("environment"));
    let missing = public_diagnostic_surface::<u64>("HEAD", Some("environment"));
    assert(environment == Some(DiagnosticSurface::Environment) && missing is None); // checks public_diagnostic_surface_rule with relay_diagnostic_policy_client::check_public_diagnostic_surface in relay_diagnostic_policy::uses_only_the_public_methods_and_exact_operations
}


pub fn check_internal_diagnostic_surface() {
    proof { reveal_strlit("GET"); reveal_strlit("POST"); }
    let live = internal_diagnostic_surface("GET", b"/internal/agent-manager/v1/live/");
    let control = internal_diagnostic_surface("POST", b"/internal/agent-manager/v1/control/");
    let ignored = internal_diagnostic_surface("GET", b"/internal/agent-manager/v1/live");
    assert(live == Some(InternalDiagnostic::Live) && control == Some(InternalDiagnostic::Control) && ignored is None); // checks internal_diagnostic_surface_rule with relay_diagnostic_policy_client::check_internal_diagnostic_surface in relay_diagnostic_policy::uses_only_the_internal_methods_and_exact_prefixes
}


pub fn check_diagnostic_request_version(version: usize) {
    let random = diagnostic_request_version(4);
    let ordered = diagnostic_request_version(7);
    assert(random && !ordered); // checks diagnostic_request_version_rule with relay_diagnostic_policy_client::check_diagnostic_request_version in relay_diagnostic_policy::respects_the_parsed_uuid_version_and_exact_peer_surface
    let accepted = diagnostic_request_version(version);
    assert(accepted <==> version == 4);
}

pub fn check_diagnostic_live_id(original: u64) {
    let live = diagnostic_live_id(DiagnosticSurface::PeerLive(original));
    let control = diagnostic_live_id::<u64>(DiagnosticSurface::PeerControl);
    assert(live == Some(original) && control is None); // checks diagnostic_live_id_rule with relay_diagnostic_policy_client::check_diagnostic_live_id in relay_diagnostic_policy::respects_the_parsed_uuid_version_and_exact_peer_surface
}

pub fn check_diagnostic_peer_surface(original: u64) {
    let live = diagnostic_peer_surface(DiagnosticSurface::PeerLive(original));
    let control = diagnostic_peer_surface::<u64>(DiagnosticSurface::PeerControl);
    let ordinary = diagnostic_peer_surface::<u64>(DiagnosticSurface::FileRead);
    assert(live && control && !ordinary); // checks diagnostic_peer_surface_rule with relay_diagnostic_policy_client::check_diagnostic_peer_surface in relay_diagnostic_policy::respects_the_parsed_uuid_version_and_exact_peer_surface
}


pub fn check_peer_write_operation(path: &[u8])
    requires
        same_fragment(path@, b"/api/v1/agents/"@, 0),
        same_fragment(path@, b"/settings"@, path@.len() - 9),
        !same_fragment(path@, b"/preferences"@, path@.len() - 12),
{
    proof { reveal_strlit("POST"); reveal_strlit("PATCH"); }
    let write = peer_write_operation(true, "PATCH", path);
    let unsigned = peer_write_operation(false, "PATCH", b"/api/v1/agents/settings");
    assert(write matches Some(operation) && operation@ == "settings"@ && unsigned is None); // checks peer_write_operation_rule with relay_diagnostic_policy_client::check_peer_write_operation in relay_diagnostic_policy::writes_log_only_verified_qualified_operations
    let missing = peer_write_operation(true, "PATCH", b"");
    assert(missing is None);
}

pub fn check_diagnostic_file_label() {
    proof { reveal_strlit("read"); reveal_strlit("write"); }
    let read = diagnostic_file_label::<u64>(DiagnosticSurface::FileRead);
    let write = diagnostic_file_label::<u64>(DiagnosticSurface::FileWrite);
    assert(read@ == "read"@ && write@ == "write"@); // checks diagnostic_file_label_rule with relay_diagnostic_policy_client::check_diagnostic_file_label in relay_diagnostic_policy::file_labels_and_authorization_events_keep_the_original_surface
}

pub fn check_diagnostic_authorization() {
    let settings = diagnostic_authorization::<u64>(DiagnosticSurface::Settings);
    let skills = diagnostic_authorization::<u64>(DiagnosticSurface::Skills);
    let file = diagnostic_authorization::<u64>(DiagnosticSurface::FileRead);
    assert(settings && skills && !file); // checks diagnostic_authorization_rule with relay_diagnostic_policy_client::check_diagnostic_authorization in relay_diagnostic_policy::file_labels_and_authorization_events_keep_the_original_surface
}

}

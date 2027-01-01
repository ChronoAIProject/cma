use cma_conversation_service::relay_http_admission::*;


#[test]
fn only_plain_public_agent_misses_can_fall_through() {
    let plain = relay_reject_missing_agent(false, false);
    let peer = relay_reject_missing_agent(false, true);
    let private = relay_reject_missing_agent(true, false);
    assert!(!plain && peer && private);
}

#[test]
fn direct_stop_precedes_shared_owner_routing() {
    let stop = relay_ingress(false, false, true, true, true);
    let peer = relay_ingress(false, true, true, false, false);
    let private = relay_ingress(true, false, true, false, false);
    let public = relay_ingress(false, false, false, false, false);
    let settings = relay_ingress(false, false, false, true, false);
    assert!(stop == RelayIngress::LocalStop && peer == RelayIngress::AuthenticatedRoute && private == RelayIngress::AuthenticatedRoute && public == RelayIngress::PublicHandler && settings == RelayIngress::AuthenticatedRoute);
}

#[test]
fn write_handoff_keeps_the_exact_route_and_feature_gate() {
    let write = relay_write_handoff(true, false, "POST", Some("files"));
    let private = relay_write_handoff(true, true, "POST", Some("files"));
    let read = relay_write_handoff(true, false, "GET", Some("files"));
    let disabled = relay_write_handoff(false, false, "POST", Some("files"));
    assert!(write && !private && !read && !disabled);
}

#[test]
fn only_the_original_signed_calls_keep_browser_proof() {
    let ordinary = relay_browser_proof(false, "POST", Some("files"), false);
    let settings = relay_browser_proof(true, "PATCH", Some("settings"), true);
    let models = relay_browser_proof(false, "GET", Some("models"), true);
    let other = relay_browser_proof(false, "POST", Some("models"), true);
    assert!(ordinary && settings && models && !other);
}

#[test]
fn an_exact_unsigned_public_write_can_capture_its_target() {
    let write = relay_public_access(false, false, true, false);
    let peer = relay_public_access(false, false, true, true);
    let private = relay_public_access(true, false, true, false);
    let cancel = relay_public_access(false, true, true, false);
    assert!(write == PublicAccessPlan::CaptureWrite && peer == PublicAccessPlan::Authorize && private == PublicAccessPlan::Skip && cancel == PublicAccessPlan::Skip);
}

#[test]
fn file_owner_must_be_current_before_checking_the_store() {
    let unready = relay_file_owner(false, Some(true), Some(true));
    let current = relay_file_owner(true, None, None);
    let store = relay_file_owner(true, Some(true), None);
    let stale = relay_file_owner(true, Some(false), Some(true));
    let accepted = relay_file_owner(true, Some(true), Some(true));
    assert!(unready == FileOwnerPlan::Refuse && current == FileOwnerPlan::ReadCurrent && store == FileOwnerPlan::CheckStore && stale == FileOwnerPlan::Refuse && accepted == FileOwnerPlan::Use);
}

#[test]
fn head_control_reaches_only_a_replica_with_settings_routing() {
    let legacy = relay_control_allowed("HEAD", false);
    let current = relay_control_allowed("HEAD", true);
    let post = relay_control_allowed("POST", false);
    assert!(!legacy && current && post);
}

#[test]
fn only_environment_get_uses_the_local_reader() {
    let allowed = relay_local_environment("GET", Some("environment"));
    let head = relay_local_environment("HEAD", Some("environment"));
    let other = relay_local_environment("GET", Some("models"));
    assert!(allowed && !head && !other);
}

#[test]
fn a_failed_frame_releases_the_relay_permit() {
    let good = relay_keep_body::<u64, u64>(&Ok(1));
    let error = relay_keep_body::<u64, u64>(&Err(3));
    assert!(good && !error);
}

#[test]
fn preferences_patch_and_nested_files_keep_the_owner() {
    let patch = relay_public_needs_owner("PATCH", Some(("preferences", None)));
    let read = relay_public_needs_owner("GET", Some(("preferences", None)));
    let options = relay_public_needs_owner("OPTIONS", Some(("files", Some("index"))));
    let nested = relay_public_needs_owner("GET", Some(("files", Some("index"))));
    let other = relay_public_needs_owner("POST", Some(("browser", Some("control/extra"))));
    assert!(patch && !read && !options && nested && !other);
}

#[test]
fn a_local_settings_path_has_no_forwarding_deadline() {
    let routed = relay_settings_deadline(true, false);
    let local = relay_settings_deadline(true, true);
    let other = relay_settings_deadline(false, false);
    assert!(routed && !local && !other);
}

#[test]
fn writer_reports_precede_the_second_draining_observation() {
    let writer_pending = relay_handoff_drain(true, true, None, None);
    let writer = relay_handoff_drain(true, true, Some(true), Some(true));
    let reader_pending = relay_handoff_drain(true, true, Some(false), None);
    let reader = relay_handoff_drain(true, true, Some(false), Some(true));
    let plain = relay_handoff_drain(false, false, Some(true), Some(true));
    assert!(writer_pending == DrainRead::ObserveWriter && writer == DrainRead::RefuseWriter && reader_pending == DrainRead::ObserveReader && reader == DrainRead::RefuseReader && plain == DrainRead::Continue);
}

#[test]
fn file_receipt_precedes_lazy_settings_proof() {
    let file = relay_write_report(true, true, true, None);
    let observe = relay_write_report(true, true, false, None);
    let settings = relay_write_report(false, true, true, Some(true));
    let mismatch = relay_write_report(true, false, false, Some(true));
    let declined = relay_write_report(true, true, false, Some(false));
    assert!(file == WriteReport::Report && observe == WriteReport::ObserveSettings && settings == WriteReport::Report && mismatch == WriteReport::None && declined == WriteReport::None);
}

#[test]
fn an_owner_lost_write_receipt_precedes_the_read_receipt() {
    let write = relay_peer_refusal(true, true, true, true, true, Some(true));
    let read = relay_peer_refusal(false, true, false, true, false, None);
    let observe = relay_peer_refusal(true, true, false, false, true, None);
    let draining = relay_peer_refusal(true, true, false, false, true, Some(true));
    let failure = relay_peer_refusal(true, true, false, false, true, Some(false));
    assert!(write == PeerRefusalPlan::WriteReceipt && read == PeerRefusalPlan::ReadReceipt && observe == PeerRefusalPlan::CheckDraining && draining == PeerRefusalPlan::ReadReceipt && failure == PeerRefusalPlan::Ordinary);
}

#[test]
fn read_and_write_handoff_use_the_actual_refusal() {
    use cma_conversation_service::relay_diagnostics::{AuthorityCheck, Refusal};
    use PeerRefusalEvidence::{OwnerResolution, SignedTokenMismatch};
    let lookup = relay_typed_peer_refusal(true, true, OwnerResolution(Refusal::OwnerLookupUnavailable), None);
    let missing = relay_typed_peer_refusal(true, true, OwnerResolution(Refusal::OwnerMemberUnavailable), None);
    let write_only = OwnerResolution(Refusal::AuthorityChanged(AuthorityCheck::ControlDestination));
    let write = relay_typed_peer_refusal(true, true, write_only, None);
    let read = relay_typed_peer_refusal(false, true, write_only, None);
    let changed = relay_typed_peer_refusal(false, true, OwnerResolution(Refusal::AuthorityChanged(AuthorityCheck::LeaseDeadline)), None);
    let not_ready = OwnerResolution(Refusal::CoordinatorNotReady);
    let observe = relay_typed_peer_refusal(true, true, not_ready, None);
    let draining = relay_typed_peer_refusal(true, true, not_ready, Some(true));
    let active = relay_typed_peer_refusal(true, true, not_ready, Some(false));
    let signed = relay_typed_peer_refusal(false, true, SignedTokenMismatch, None);
    assert!(lookup == PeerRefusalPlan::Ordinary && missing == PeerRefusalPlan::WriteReceipt
        && write == PeerRefusalPlan::WriteReceipt && read == PeerRefusalPlan::Ordinary
        && changed == PeerRefusalPlan::ReadReceipt && observe == PeerRefusalPlan::CheckDraining
        && draining == PeerRefusalPlan::ReadReceipt && active == PeerRefusalPlan::Ordinary
        && signed == PeerRefusalPlan::ReadReceipt);
}

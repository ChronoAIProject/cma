use cma_conversation_service::relay_http_admission::*;
use vstd::prelude::*;

verus! {


pub fn only_plain_public_agent_misses_can_fall_through() {
    let plain = relay_reject_missing_agent(false, false);
    let peer = relay_reject_missing_agent(false, true);
    let private = relay_reject_missing_agent(true, false);
    assert(!plain && peer && private); // checks relay_reject_missing_agent_rule with only_plain_public_agent_misses_can_fall_through in relay_http_admission::only_plain_public_agent_misses_can_fall_through
}

pub fn direct_stop_precedes_shared_owner_routing() {
    let stop = relay_ingress(false, false, true, true, true);
    let peer = relay_ingress(false, true, true, false, false);
    let private = relay_ingress(true, false, true, false, false);
    let public = relay_ingress(false, false, false, false, false);
    let settings = relay_ingress(false, false, false, true, false);
    assert(stop == RelayIngress::LocalStop && peer == RelayIngress::AuthenticatedRoute && private == RelayIngress::AuthenticatedRoute && public == RelayIngress::PublicHandler && settings == RelayIngress::AuthenticatedRoute); // checks relay_ingress_rule with direct_stop_precedes_shared_owner_routing in relay_http_admission::direct_stop_precedes_shared_owner_routing
}

pub fn write_handoff_keeps_the_exact_route_and_feature_gate() {
    let write = relay_write_handoff(true, false, "POST", Some("files"));
    let private = relay_write_handoff(true, true, "POST", Some("files"));
    let read = relay_write_handoff(true, false, "GET", Some("files"));
    let disabled = relay_write_handoff(false, false, "POST", Some("files"));
    proof { reveal_strlit("GET"); reveal_strlit("POST"); reveal_strlit("files"); }
    assert(write && !private && !read && !disabled); // checks relay_write_handoff_rule with write_handoff_keeps_the_exact_route_and_feature_gate in relay_http_admission::write_handoff_keeps_the_exact_route_and_feature_gate
}

pub fn only_the_original_signed_calls_keep_browser_proof() {
    let ordinary = relay_browser_proof(false, "POST", Some("files"), false);
    let settings = relay_browser_proof(true, "PATCH", Some("settings"), true);
    let models = relay_browser_proof(false, "GET", Some("models"), true);
    let other = relay_browser_proof(false, "POST", Some("models"), true);
    proof { reveal_strlit("GET"); reveal_strlit("PATCH"); reveal_strlit("POST"); reveal_strlit("files"); reveal_strlit("models"); reveal_strlit("settings"); }
    assert(ordinary && settings && models && !other); // checks relay_browser_proof_rule with only_the_original_signed_calls_keep_browser_proof in relay_http_admission::only_the_original_signed_calls_keep_browser_proof
}

pub fn an_exact_unsigned_public_write_can_capture_its_target() {
    let write = relay_public_access(false, false, true, false);
    let peer = relay_public_access(false, false, true, true);
    let private = relay_public_access(true, false, true, false);
    let cancel = relay_public_access(false, true, true, false);
    assert(write == PublicAccessPlan::CaptureWrite && peer == PublicAccessPlan::Authorize && private == PublicAccessPlan::Skip && cancel == PublicAccessPlan::Skip); // checks relay_public_access_rule with an_exact_unsigned_public_write_can_capture_its_target in relay_http_admission::an_exact_unsigned_public_write_can_capture_its_target
}

pub fn file_owner_must_be_current_before_checking_the_store() {
    let unready = relay_file_owner(false, Some(true), Some(true));
    let current = relay_file_owner(true, None, None);
    let store = relay_file_owner(true, Some(true), None);
    let stale = relay_file_owner(true, Some(false), Some(true));
    let accepted = relay_file_owner(true, Some(true), Some(true));
    assert(unready == FileOwnerPlan::Refuse && current == FileOwnerPlan::ReadCurrent && store == FileOwnerPlan::CheckStore && stale == FileOwnerPlan::Refuse && accepted == FileOwnerPlan::Use); // checks relay_file_owner_rule with file_owner_must_be_current_before_checking_the_store in relay_http_admission::file_owner_must_be_current_before_checking_the_store
}

pub fn head_control_reaches_only_a_replica_with_settings_routing() {
    let legacy = relay_control_allowed("HEAD", false);
    let current = relay_control_allowed("HEAD", true);
    let post = relay_control_allowed("POST", false);
    proof { reveal_strlit("HEAD"); reveal_strlit("POST"); }
    assert(!legacy && current && post); // checks relay_control_allowed_rule with head_control_reaches_only_a_replica_with_settings_routing in relay_http_admission::head_control_reaches_only_a_replica_with_settings_routing
}

pub fn only_environment_get_uses_the_local_reader() {
    let allowed = relay_local_environment("GET", Some("environment"));
    let head = relay_local_environment("HEAD", Some("environment"));
    let other = relay_local_environment("GET", Some("models"));
    proof { reveal_strlit("GET"); reveal_strlit("HEAD"); reveal_strlit("environment"); reveal_strlit("models"); }
    assert(allowed && !head && !other); // checks relay_local_environment_rule with only_environment_get_uses_the_local_reader in relay_http_admission::only_environment_get_uses_the_local_reader
}

pub fn a_failed_frame_releases_the_relay_permit() {
    let good = relay_keep_body::<u64, u64>(&Ok(1));
    let error = relay_keep_body::<u64, u64>(&Err(3));
    assert(good && !error); // checks relay_keep_body_rule with a_failed_frame_releases_the_relay_permit in relay_http_admission::a_failed_frame_releases_the_relay_permit
}

pub fn preferences_patch_and_nested_files_keep_the_owner() {
    let patch = relay_public_needs_owner("PATCH", Some(("preferences", None)));
    let read = relay_public_needs_owner("GET", Some(("preferences", None)));
    let options = relay_public_needs_owner("OPTIONS", Some(("files", Some("index"))));
    let nested = relay_public_needs_owner("GET", Some(("files", Some("index"))));
    let other = relay_public_needs_owner("POST", Some(("browser", Some("control/extra"))));
    proof { reveal_strlit("GET"); reveal_strlit("OPTIONS"); reveal_strlit("PATCH"); reveal_strlit("POST"); reveal_strlit("browser"); reveal_strlit("control/extra"); reveal_strlit("files"); reveal_strlit("index"); reveal_strlit("preferences"); }
    assert(patch && !read && !options && nested && !other); // checks relay_public_needs_owner_rule with preferences_patch_and_nested_files_keep_the_owner in relay_http_admission::preferences_patch_and_nested_files_keep_the_owner
}

pub fn a_local_settings_path_has_no_forwarding_deadline() {
    let routed = relay_settings_deadline(true, false);
    let local = relay_settings_deadline(true, true);
    let other = relay_settings_deadline(false, false);
    assert(routed && !local && !other); // checks relay_settings_deadline_rule with a_local_settings_path_has_no_forwarding_deadline in relay_http_admission::a_local_settings_path_has_no_forwarding_deadline
}

pub fn writer_reports_precede_the_second_draining_observation() {
    let writer_pending = relay_handoff_drain(true, true, None, None);
    let writer = relay_handoff_drain(true, true, Some(true), Some(true));
    let reader_pending = relay_handoff_drain(true, true, Some(false), None);
    let reader = relay_handoff_drain(true, true, Some(false), Some(true));
    let plain = relay_handoff_drain(false, false, Some(true), Some(true));
    assert(writer_pending == DrainRead::ObserveWriter && writer == DrainRead::RefuseWriter && reader_pending == DrainRead::ObserveReader && reader == DrainRead::RefuseReader && plain == DrainRead::Continue); // checks relay_handoff_drain_rule with writer_reports_precede_the_second_draining_observation in relay_http_admission::writer_reports_precede_the_second_draining_observation
}

pub fn file_receipt_precedes_lazy_settings_proof() {
    let file = relay_write_report(true, true, true, None);
    let observe = relay_write_report(true, true, false, None);
    let settings = relay_write_report(false, true, true, Some(true));
    let mismatch = relay_write_report(true, false, false, Some(true));
    let declined = relay_write_report(true, true, false, Some(false));
    assert(file == WriteReport::Report && observe == WriteReport::ObserveSettings && settings == WriteReport::Report && mismatch == WriteReport::None && declined == WriteReport::None); // checks relay_write_report_rule with file_receipt_precedes_lazy_settings_proof in relay_http_admission::file_receipt_precedes_lazy_settings_proof
}

pub fn an_owner_lost_write_receipt_precedes_the_read_receipt() {
    let write = relay_peer_refusal(true, true, true, true, true, Some(true));
    let read = relay_peer_refusal(false, true, false, true, false, None);
    let observe = relay_peer_refusal(true, true, false, false, true, None);
    let draining = relay_peer_refusal(true, true, false, false, true, Some(true));
    let failure = relay_peer_refusal(true, true, false, false, true, Some(false));
    assert(write == PeerRefusalPlan::WriteReceipt && read == PeerRefusalPlan::ReadReceipt && observe == PeerRefusalPlan::CheckDraining && draining == PeerRefusalPlan::ReadReceipt && failure == PeerRefusalPlan::Ordinary); // checks relay_peer_refusal_rule with an_owner_lost_write_receipt_precedes_the_read_receipt in relay_http_admission::an_owner_lost_write_receipt_precedes_the_read_receipt
}

pub fn read_and_write_handoff_use_the_actual_refusal() {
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
    assert(lookup == PeerRefusalPlan::Ordinary && missing == PeerRefusalPlan::WriteReceipt
        && write == PeerRefusalPlan::WriteReceipt && read == PeerRefusalPlan::Ordinary
        && changed == PeerRefusalPlan::ReadReceipt && observe == PeerRefusalPlan::CheckDraining
        && draining == PeerRefusalPlan::ReadReceipt && active == PeerRefusalPlan::Ordinary
        && signed == PeerRefusalPlan::ReadReceipt); // checks relay_typed_peer_refusal_rule with read_and_write_handoff_use_the_actual_refusal in relay_http_admission::read_and_write_handoff_use_the_actual_refusal
}

pub fn public_and_private_ingress_observe_only_the_reached_subject() {
    let stop = relay_entry(false, false, false, None, None, None);
    let owner = relay_entry(false, false, false, Some(false), None, None);
    let stop_subject = relay_entry(false, false, true, Some(true), Some(true), None);
    let local = relay_entry(false, false, true, Some(true), Some(true), Some(false));
    let control = relay_entry(false, false, true, Some(true), Some(false), Some(true));
    let private = relay_entry(true, true, false, None, None, None);
    let signed = relay_entry(false, true, false, None, None, None);
    let unsigned_refused = relay_entry(false, false, false, Some(false), Some(true), Some(false));
    let unsigned_allowed = relay_entry(false, false, false, Some(false), Some(true), Some(true));
    let ordinary = relay_entry(false, false, false, Some(false), Some(false), None);
    assert(stop == RelayEntry::ObserveStop && owner == RelayEntry::ObserveOwner
        && stop_subject == RelayEntry::ObserveSubject && local == RelayEntry::LocalHandler
        && control == RelayEntry::LocalControl && private == RelayEntry::RouteOwner
        && signed == RelayEntry::ObserveSubject && unsigned_refused == RelayEntry::RejectSubject
        && unsigned_allowed == RelayEntry::RouteOwner && ordinary == RelayEntry::LocalHandler); // checks relay_entry_rule with public_and_private_ingress_observe_only_the_reached_subject in relay_http_admission::public_and_private_ingress_observe_only_the_reached_subject
}

pub fn only_an_unsigned_cancellation_uses_the_local_agent() {
    let local = relay_cancellation_entry(Some(17u64), false);
    let signed = relay_cancellation_entry(Some(17u64), true);
    let absent = relay_cancellation_entry::<u64>(None, false);
    let signed_absent = relay_cancellation_entry::<u64>(None, true);
    assert(local == CancellationEntry::Local(17) && signed == CancellationEntry::Route(Some(17))
        && absent == CancellationEntry::Route(None) && signed_absent == CancellationEntry::Route(None)); // checks relay_cancellation_entry_rule with only_an_unsigned_cancellation_uses_the_local_agent in relay_http_admission::only_an_unsigned_cancellation_uses_the_local_agent
}

pub fn only_a_reached_matching_handoff_observation_qualifies() {
    let skip = relay_handoff_observation(false, None);
    let other_route = relay_handoff_observation(false, Some(true));
    let reached = relay_handoff_observation(true, None);
    let rejected = relay_handoff_observation(true, Some(false));
    let accepted = relay_handoff_observation(true, Some(true));
    assert(skip == HandoffObservation::Skip && other_route == HandoffObservation::Skip
        && reached == HandoffObservation::Observe && rejected == HandoffObservation::Skip
        && accepted == HandoffObservation::Qualify); // checks relay_handoff_observation_rule with only_a_reached_matching_handoff_observation_qualifies in relay_http_admission::only_a_reached_matching_handoff_observation_qualifies
}

pub fn empty_local_file_reads_only_recover_from_the_exact_owner_loss() {
    use cma_conversation_service::relay_diagnostics::{AuthorityCheck, Refusal};
    let changed = Refusal::AuthorityChanged(AuthorityCheck::LeaseDeadline);
    let other = Refusal::AuthorityChanged(AuthorityCheck::ControlDestination);
    let allowed = relay_local_read_after_refusal(true, 0, changed);
    let body = relay_local_read_after_refusal(true, 1, changed);
    let write = relay_local_read_after_refusal(false, 0, changed);
    let unrelated = relay_local_read_after_refusal(true, 0, other);
    let not_ready = relay_local_read_after_refusal(true, 0, Refusal::CoordinatorNotReady);
    assert(allowed && !body && !write && !unrelated && !not_ready); // checks relay_local_read_after_refusal_rule with empty_local_file_reads_only_recover_from_the_exact_owner_loss in relay_http_admission::empty_local_file_reads_only_recover_from_the_exact_owner_loss
}

}

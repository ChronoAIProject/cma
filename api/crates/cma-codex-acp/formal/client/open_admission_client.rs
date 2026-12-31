use cma_codex_acp::{
    match_sent_server, matching_open_config, open_advance_evidence, open_binding_encoded_size,
    open_binding_inventory, open_bound_probe, open_inventory_evidence, open_queue_binding,
    open_read_binding, open_read_challenge, open_read_fields, open_read_session,
    open_server_observation, open_ticket_reservation, queued_ticket_index, BindingInventory,
    BoundOpenProbe, OpenInventoryEvidence, QueuedTarget, ReadOpenRefusal, SessionVersion,
    TicketReservation,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn open_read_checks_identity_before_evidence(
    session: &str,
    valid_digest: &str,
    valid_challenge: &str,
)
    requires
        session.spec_bytes().len() == 7,
        valid_digest.spec_bytes().len() == 67,
        valid_digest.spec_bytes().take(3) =~= seq![118u8, 49u8, 58u8],
        forall |i: int| 0 <= i < valid_digest.spec_bytes().skip(3).len()
            ==> 48 <= #[trigger] valid_digest.spec_bytes().skip(3)[i] <= 57,
        valid_challenge.spec_bytes().len() == 16,
        forall |i: int| 0 <= i < 16 ==> 65 <= #[trigger] valid_challenge.spec_bytes()[i] <= 90,
{
    let valid = open_read_session(Some(session));
    let missing = open_read_session(None);
    assert(valid == Some(session) && missing.is_none()); // checks open_read_session_rule as open-read-session with admission::open_read_checks_identity_before_evidence in open_admission::tests::read_identity_boundaries
    let supplied = open_read_binding(Some(valid_digest));
    let malformed = open_read_binding(None);
    assert(supplied == Some(valid_digest) && malformed.is_none()); // checks open_read_binding_rule as open-read-binding with admission::open_read_checks_identity_before_evidence in open_admission::tests::read_identity_boundaries
    let nonce = open_read_challenge(Some(valid_challenge));
    let short = open_read_challenge(None);
    assert(nonce == Some(valid_challenge) && short.is_none()); // checks open_read_challenge_rule as open-read-challenge with admission::open_read_checks_identity_before_evidence in open_admission::tests::read_identity_boundaries
    let allowed = open_read_fields(Some(session), Some(valid_digest), Some(valid_challenge));
    let no_session = open_read_fields(None, None, None);
    let missing_binding = open_read_fields(Some(session), None, None);
    let missing_challenge = open_read_fields(Some(session), Some(valid_digest), None);
    assert((allowed matches Ok((actual_session, actual_digest, actual_challenge)) && actual_session == session && actual_digest == valid_digest && actual_challenge == valid_challenge) && no_session == Err(ReadOpenRefusal::Session) && missing_binding == Err(ReadOpenRefusal::Binding) && missing_challenge == Err(ReadOpenRefusal::Challenge)); // checks open_read_fields_rule as open-read-fields with admission::open_read_checks_identity_before_evidence in open_admission::tests::read_identity_boundaries
}

pub fn open_binding_requires_exact_inventory_and_config_size() {
    let stored: &[u8] = &[3u8];
    let absent = open_binding_inventory::<u8>(BindingInventory::Absent);
    let invalid = open_binding_inventory::<u8>(BindingInventory::Malformed);
    let known = open_binding_inventory(BindingInventory::Array(stored));
    assert(absent is Some && absent->Some_0@.len() == 0 && invalid.is_none() && known == Some(stored)); // checks open_binding_inventory_rule as open-binding-inventory with admission::open_binding_requires_exact_inventory_and_config_size in open_admission::tests::binding_boundaries
    let last = open_binding_encoded_size(65_536);
    let over = open_binding_encoded_size(65_537);
    assert(last && !over); // checks open_binding_encoded_rule as open-binding-size with admission::open_binding_requires_exact_inventory_and_config_size in open_admission::tests::binding_boundaries
    let match_text = match_sent_server(Some("config"), Some("config"));
    let wrong = match_sent_server(Some("config"), Some("other"));
    let missing = match_sent_server(None, None);
    assert(match_text && !wrong && missing); // checks match_sent_server_rule as open-sent-config with admission::open_binding_requires_exact_inventory_and_config_size in open_admission::tests::binding_boundaries
}

pub fn queue_targets_retain_the_first_matching_reservation() {
    let targets = [
        QueuedTarget { ticket_id: 7, session_id: String::new(), instance_id: 9, generation: 1, invalid: false },
        QueuedTarget { ticket_id: 7, session_id: String::new(), instance_id: 8, generation: 3, invalid: false },
    ];
    let first = queued_ticket_index(&targets, 7);
    let missing = queued_ticket_index(&targets, 8);
    assert(first == Some(0usize) && missing.is_none()); // checks queued_ticket_index_rule as open-ticket-index with admission::queue_targets_retain_the_first_matching_reservation in open_admission::tests::ticket_boundaries
    let bound = open_queue_binding(Some("thread"), Some(9));
    let unbound = open_queue_binding(Some("thread"), None);
    assert(bound == Some(("thread", 9u64)) && unbound.is_none()); // checks open_queue_binding_rule as open-ticket-binding with admission::queue_targets_retain_the_first_matching_reservation in open_admission::tests::ticket_boundaries
    let picked = open_ticket_reservation(Some("thread"), 9);
    let untargeted = open_ticket_reservation(None, 10);
    assert(picked == TicketReservation::Targeted { session: "thread", ticket: 9 } && untargeted is Untargeted); // checks open_ticket_reservation_rule as open-ticket-reservation with admission::queue_targets_retain_the_first_matching_reservation in open_admission::tests::ticket_boundaries
}

pub fn open_config_uses_the_requested_server_and_workspace() {
    let first = 3u8;
    let second = 8u8;
    let sent: &[(&str, &u8)] = &[("access", &first), ("other", &second)];
    let configured: &[&str] = &["access"];
    let selected = open_server_observation(Some("access"), &[], sent);
    let already_configured = open_server_observation(Some("access"), configured, sent);
    let not_sent = open_server_observation(Some("missing"), &[], sent);
    assert(selected == Some(&first) && already_configured.is_none() && not_sent.is_none()); // checks open_server_observation_rule as open-server-observation with admission::open_config_uses_the_requested_server_and_workspace in open_admission::tests::binding_boundaries
    let working = matching_open_config("/repo", "/repo", Some(15u8));
    let mismatch = matching_open_config("/repo", "/other", Some(15u8));
    assert(working == Some(15u8) && mismatch.is_none()); // checks open_workspace_config_rule as open-workspace-config with admission::open_config_uses_the_requested_server_and_workspace in open_admission::tests::binding_boundaries
    let present = open_inventory_evidence(Some(&first));
    let absent = open_inventory_evidence::<u8>(None);
    assert((present matches OpenInventoryEvidence::Read(reply) && reply == &first) && absent is Refuse); // checks open_inventory_evidence_rule as open-inventory-evidence with admission::open_config_uses_the_requested_server_and_workspace in open_admission::tests::binding_boundaries
    let empty = open_advance_evidence(Some(&first), true);
    let blocked = open_advance_evidence(Some(&first), false);
    assert(empty == Some(&first) && blocked.is_none()); // checks open_advance_evidence_rule as open-advance-evidence with admission::open_config_uses_the_requested_server_and_workspace in open_admission::tests::binding_boundaries
}

pub fn open_bound_probe_limits_evidence_to_the_current_instance() {
    let same = open_bound_probe(SessionVersion { generation: 5, instance: 7 }, "/repo", BoundOpenProbe {
        exists: true, closing: false, version: SessionVersion { generation: 5, instance: 7 }, cwd: Some("/repo"),
    });
    let replaced = open_bound_probe(SessionVersion { generation: 5, instance: 7 }, "/repo", BoundOpenProbe {
        exists: true, closing: false, version: SessionVersion { generation: 6, instance: 7 }, cwd: Some("/repo"),
    });
    let changing = open_bound_probe(SessionVersion { generation: 5, instance: 7 }, "/repo", BoundOpenProbe {
        exists: true, closing: true, version: SessionVersion { generation: 5, instance: 7 }, cwd: Some("/repo"),
    });
    assert(same && !replaced && !changing); // checks open_bound_probe_rule as open-bound-probe with admission::open_bound_probe_limits_evidence_to_the_current_instance in open_admission::tests::binding_boundaries
}

}

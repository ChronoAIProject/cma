use cma_conversation_service::relay_http_rules::*;
use vstd::prelude::*;

verus! {


pub fn private_control_and_live_prefixes_stay_distinct() {
    let control = relay_agent_path(true, true);
    let live = relay_agent_path(true, false);
    let public = relay_agent_path(false, true);
    assert(control == AgentPath::PrivateControl && live == AgentPath::PrivateLive && public == AgentPath::Public); // checks relay_agent_path_rule with private_control_and_live_prefixes_stay_distinct in relay_http_rules::private_control_and_live_prefixes_stay_distinct
}

pub fn agent_ids_use_the_original_ascii_alphabet() {
    let allowed = relay_agent_segment(&[65u8, 95, 45, 57]);
    let slash = relay_agent_segment(&[65u8, 47]);
    let empty = relay_agent_segment(&[]);
    assert(allowed && !slash && !empty); // checks relay_agent_segment_rule with agent_ids_use_the_original_ascii_alphabet in relay_http_rules::agent_ids_use_the_original_ascii_alphabet
}

pub fn settings_requires_patch_and_a_named_agent() {
    let patch = relay_settings_path("PATCH", "agent", "settings");
    let get = relay_settings_path("GET", "agent", "settings");
    let bare = relay_settings_path("PATCH", "", "settings");
    let extra = relay_settings_path("PATCH", "agent", "settings/extra");
    proof { reveal_strlit("PATCH"); reveal_strlit("GET"); reveal_strlit("agent"); reveal_strlit(""); reveal_strlit("settings"); reveal_strlit("settings/extra"); }
    assert(patch && !get && !bare && !extra); // checks relay_settings_path_rule with settings_requires_patch_and_a_named_agent in relay_http_rules::settings_requires_patch_and_a_named_agent
}

pub fn the_projected_owner_wins_over_a_second_peer_proof() {
    let present = relay_peer_proof(false, true, Some(19u64));
    let projected = relay_peer_proof(true, true, Some(7u64));
    let missing = relay_peer_proof::<u64>(false, true, None);
    let ordinary = relay_peer_proof::<u64>(false, false, None);
    assert(present == PeerProofPlan::Verify(19u64) && projected == PeerProofPlan::Continue && missing == PeerProofPlan::Missing && ordinary == PeerProofPlan::Continue); // checks relay_peer_proof_rule with the_projected_owner_wins_over_a_second_peer_proof in relay_http_rules::the_projected_owner_wins_over_a_second_peer_proof
}

pub fn only_ordinary_ingress_uses_public_capacity() {
    let private = relay_internal_pool(true, false, false);
    let peer = relay_internal_pool(false, true, false);
    let projected = relay_internal_pool(false, false, true);
    let ordinary = relay_internal_pool(false, false, false);
    assert(private && peer && projected && !ordinary); // checks relay_internal_pool_rule with only_ordinary_ingress_uses_public_capacity in relay_http_rules::only_ordinary_ingress_uses_public_capacity
}

pub fn draining_is_observed_only_for_a_signed_handoff() {
    let prepare = relay_availability(false, true, false, true, None, None);
    let query = relay_availability(false, true, false, true, Some(true), None);
    let before = relay_availability(false, true, false, false, Some(true), None);
    let draining = relay_availability(false, true, false, true, Some(true), Some(false));
    let unsigned = relay_availability(false, true, false, false, Some(true), Some(false));
    let ready = relay_availability(false, false, false, false, None, Some(true));
    assert(prepare == RelayAvailability::CheckDraining && query == RelayAvailability::CheckReady && before == RelayAvailability::CheckReady && draining == RelayAvailability::DrainingPeer && unsigned == RelayAvailability::Refuse && ready == RelayAvailability::Ready); // checks relay_availability_rule with draining_is_observed_only_for_a_signed_handoff in relay_http_rules::draining_is_observed_only_for_a_signed_handoff
}

pub fn the_local_owner_precedes_remote_refusal_and_forwarding() {
    let local = relay_owner_dispatch("owner", "owner", true, true);
    let settings = relay_owner_dispatch("remote", "local", true, true);
    let private = relay_owner_dispatch("remote", "local", false, true);
    let forward = relay_owner_dispatch("remote", "local", false, false);
    proof { reveal_strlit("owner"); reveal_strlit("remote"); reveal_strlit("local"); }
    assert(local == OwnerDispatch::Local && settings == OwnerDispatch::RefuseSettings && private == OwnerDispatch::RefusePeer && forward == OwnerDispatch::Forward); // checks relay_owner_dispatch_rule with the_local_owner_precedes_remote_refusal_and_forwarding in relay_http_rules::the_local_owner_precedes_remote_refusal_and_forwarding
}

pub fn fresh_settings_non_entry_allows_exactly_one_retry() {
    let allowed = relay_retarget(true, false, false, &Err::<u64, _>(Failure::WriteNotEntered));
    let peer = relay_retarget(true, true, false, &Err::<u64, _>(Failure::WriteNotEntered));
    let retried = relay_retarget(true, false, true, &Err::<u64, _>(Failure::WriteNotEntered));
    let ambiguous = relay_retarget(true, false, false, &Err::<u64, _>(Failure::Transport));
    let no_settings = relay_retarget(false, false, false, &Err::<u64, _>(Failure::WriteNotEntered));
    assert(allowed && !peer && !retried && !ambiguous && !no_settings); // checks relay_retarget_rule with fresh_settings_non_entry_allows_exactly_one_retry in relay_http_rules::fresh_settings_non_entry_allows_exactly_one_retry
}

pub fn same_or_prior_owner_epoch_cannot_take_over() {
    let newer = relay_newer_owner(19, 20);
    let same = relay_newer_owner(19, 19);
    let old = relay_newer_owner(19, 18);
    assert(newer && !same && !old); // checks relay_newer_owner_rule with same_or_prior_owner_epoch_cannot_take_over in relay_http_rules::same_or_prior_owner_epoch_cannot_take_over
}

pub fn attachment_and_file_body_limits_keep_precedence() {
    let attachment = relay_body_class(Some("attachments"));
    let files = relay_body_class(Some("files"));
    let ordinary = relay_body_class(Some("models"));
    proof { reveal_strlit("attachments"); reveal_strlit("files"); reveal_strlit("models"); }
    assert(attachment == RelayBodyClass::Attachment && files == RelayBodyClass::File && ordinary == RelayBodyClass::Ordinary); // checks relay_body_class_rule with attachment_and_file_body_limits_keep_precedence in relay_http_rules::attachment_and_file_body_limits_keep_precedence
}

pub fn only_legacy_private_control_accepts_an_epoch_zero_owner() {
    let current = RelayOwnerToken { agent: "agent", instance: "owner", epoch: 14, protocol: 1 };
    let legacy = RelayOwnerToken { epoch: 0, ..current };
    let stale = RelayOwnerToken { epoch: 13, ..current };
    let other = RelayOwnerToken { instance: "other", ..legacy };
    let exact = relay_signed_owner(current, current, AgentPath::Public);
    let control = relay_signed_owner(legacy, current, AgentPath::PrivateControl);
    let live = relay_signed_owner(legacy, current, AgentPath::PrivateLive);
    let wrong_instance = relay_signed_owner(other, current, AgentPath::PrivateControl);
    let old_epoch = relay_signed_owner(stale, current, AgentPath::PrivateControl);
    proof { reveal_strlit("owner"); reveal_strlit("other"); }
    assert(exact && control && !live && !wrong_instance && !old_epoch); // checks relay_signed_owner_rule with only_legacy_private_control_accepts_an_epoch_zero_owner in relay_http_rules::only_legacy_private_control_accepts_an_epoch_zero_owner
}

pub fn retained_skill_status_is_for_reads_only() {
    let skill = relay_missing_owner("HEAD", Some(("skills", None)));
    let mutating_skill = relay_missing_owner("POST", Some(("skills", None)));
    let models = relay_missing_owner("GET", Some(("models", None)));
    let files = relay_missing_owner("DELETE", Some(("files", Some("item"))));
    let unrelated = relay_missing_owner("GET", Some(("settings", None)));
    proof { reveal_strlit("HEAD"); reveal_strlit("GET"); reveal_strlit("POST"); reveal_strlit("skills"); reveal_strlit("models"); reveal_strlit("files"); reveal_strlit("settings"); }
    assert(skill == UnavailableOwnerRoute::RetainedSkill && mutating_skill == UnavailableOwnerRoute::Refuse && models == UnavailableOwnerRoute::Local && files == UnavailableOwnerRoute::Local && unrelated == UnavailableOwnerRoute::Refuse); // checks relay_missing_owner_rule with retained_skill_status_is_for_reads_only in relay_http_rules::retained_skill_status_is_for_reads_only
}

pub fn disabled_settings_refuses_a_peer_but_keeps_local_ingress() {
    let peer = relay_settings_hop(true, false, true);
    let local = relay_settings_hop(true, false, false);
    let enabled = relay_settings_hop(true, true, true);
    let other = relay_settings_hop(false, false, true);
    assert(peer == SettingsHop::RefusePeer && local == SettingsHop::Local && enabled == SettingsHop::Usual && other == SettingsHop::Usual); // checks relay_settings_hop_rule with disabled_settings_refuses_a_peer_but_keeps_local_ingress in relay_http_rules::disabled_settings_refuses_a_peer_but_keeps_local_ingress
}

pub fn only_authenticated_non_entry_uses_the_retained_write_target() {
    let write = relay_recovery(&Err::<u64, _>(Failure::WriteNotEntered), true, true);
    let read = relay_recovery(&Err::<u64, _>(Failure::WriteNotEntered), false, true);
    let ambiguous = relay_recovery(&Err::<u64, _>(Failure::Transport), true, false);
    assert(write == RelayRecovery::RetainedWrite && read == RelayRecovery::TryRead && ambiguous == RelayRecovery::Finish); // checks relay_recovery_rule with only_authenticated_non_entry_uses_the_retained_write_target in relay_http_rules::only_authenticated_non_entry_uses_the_retained_write_target
}

pub fn nonempty_file_reads_cannot_take_the_local_fallback() {
    let empty = relay_local_read(true, 0, true);
    let body = relay_local_read(true, 1, true);
    let different_error = relay_local_read(true, 0, false);
    assert(empty && !body && !different_error); // checks relay_local_read_rule with nonempty_file_reads_cannot_take_the_local_fallback in relay_http_rules::nonempty_file_reads_cannot_take_the_local_fallback
}

pub fn only_authenticated_non_entry_is_replayable() {
    let written = Ok(17u64);
    let signature = Err::<u64, _>(Failure::Signature);
    let connect = Err::<u64, _>(Failure::Connect);
    let transport = Err::<u64, _>(Failure::Transport);
    let not_entered = Err::<u64, _>(Failure::WriteNotEntered);
    let emitted = relay_write_not_entered(&written);
    let rejected = relay_write_not_entered(&signature);
    let disconnected = relay_write_not_entered(&connect);
    let unavailable = relay_write_not_entered(&transport);
    let verified = relay_write_not_entered(&not_entered);
    assert(!emitted && !rejected && !disconnected && !unavailable && verified); // checks relay_write_not_entered_rule with only_authenticated_non_entry_is_replayable in relay_http_rules::only_authenticated_non_entry_is_replayable
}

}

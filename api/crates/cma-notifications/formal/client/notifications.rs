use cma_notifications::rules::*;
use vstd::prelude::*;

verus! {

pub fn check_audience() {
    proof { reveal_strlit("ada"); reveal_strlit("ben"); }
    let own = Registration { subject: "ada", first_seen_at: 20 };
    let later = Registration { subject: "ada", first_seen_at: 21 };
    let foreign = Registration { subject: "ben", first_seen_at: 19 };
    let at_cutoff = audience_includes(Audience::Broadcast(20), "ada", Some(own));
    let after_cutoff = audience_includes(Audience::Broadcast(20), "ada", Some(later));
    let foreign_row = audience_includes(Audience::Broadcast(20), "ada", Some(foreign));
    let direct = audience_includes(Audience::Direct("ada"), "ada", None);
    assert(at_cutoff && !after_cutoff && !foreign_row && direct); // checks audience_includes_result with notifications::check_audience in audience_cutoff_checks_the_same_subject
}

pub fn check_visible() {
    proof { reveal_strlit("ada"); reveal_strlit("ben"); }
    let live = Visibility { audience: Audience::Direct("ada"), withdrawn: false, expires_at: 40 };
    let withdrawn = Visibility { audience: Audience::Direct("ada"), withdrawn: true, expires_at: 40 };
    let before_expiry = visible(live, "ada", None, 39);
    let at_expiry = visible(live, "ada", None, 40);
    let after_withdrawal = visible(withdrawn, "ada", None, 39);
    let foreign = visible(live, "ben", None, 39);
    assert(before_expiry && !at_expiry && !after_withdrawal && !foreign); // checks visible_result with notifications::check_visible in visibility_stops_at_expiry_or_withdrawal
}

pub fn check_unread() {
    let covered = is_unread(10, 10, false);
    let marked = is_unread(12, 10, true);
    let unmarked = is_unread(11, 10, false);
    assert(!covered && !marked && unmarked); // checks unread_result with notifications::check_unread in either_read_mark_covers_a_notification
}

pub fn check_read_through() {
    proof { reveal_strlit("ada"); reveal_strlit("ben"); }
    let first = advance_read_through("ada", 8, InboxWatermark { subject: "ada", position: 10 }, 13);
    let stale = advance_read_through("ada", 10, InboxWatermark { subject: "ada", position: 8 }, 13);
    let future = advance_read_through("ada", 10, InboxWatermark { subject: "ada", position: 14 }, 13);
    let foreign = advance_read_through("ada", 10, InboxWatermark { subject: "ben", position: 12 }, 13);
    assert(first == Some(10) && stale == Some(10) && future is None && foreign is None); // checks advance_read_through_result with notifications::check_read_through in read_all_preserves_later_arrivals
}

pub fn check_presentation() {
    let item = Visibility { audience: Audience::Direct("ada"), withdrawn: false, expires_at: 90 };
    let none = PresentationTimes { browser: None, key: None };
    let key_first = plan_presentation(item, "ada", None, 42, CredentialClass::Key, none);
    let key_only = PresentationTimes { browser: None, key: Some(42) };
    let browser = plan_presentation(item, "ada", None, 55, CredentialClass::PersonBrowser, key_only);
    let both = PresentationTimes { browser: Some(55), key: Some(42) };
    let retried = plan_presentation(item, "ada", None, 80, CredentialClass::PersonBrowser, both);
    let expired = plan_presentation(item, "ada", None, 90, CredentialClass::PersonBrowser, both);
    assert(key_first == (Presentation::Record { class: CredentialClass::Key, at: 42 }) && browser == (Presentation::Record { class: CredentialClass::PersonBrowser, at: 55 }) && retried == Presentation::Retain(55) && expired is Missing); // checks presentation_result with notifications::check_presentation in browser_receipt_survives_an_earlier_key_acknowledgement
}

pub fn check_admin_send() {
    let count = AudienceCount { audience: Audience::Broadcast(20), recipients: 8 };
    let preview = ConfirmedPreview { administrator: "ada", count, expires_at: 30 };
    let target = AdminTarget::Broadcast;
    let forbidden = plan_admin_send(false, "ada", target, count, Some(preview), 29);
    let changed = AudienceCount { audience: Audience::Broadcast(20), recipients: 9 };
    let reconfirm = plan_admin_send(true, "ada", target, changed, Some(preview), 29);
    let expired = plan_admin_send(true, "ada", target, count, Some(preview), 30);
    let foreign_target = plan_admin_send(true, "ada", AdminTarget::Direct("ben"), count, Some(preview), 29);
    let send = plan_admin_send(true, "ada", target, count, Some(preview), 29);
    let ghost broadcasts_once = send == (AdminSend::Insert { audience: Audience::Broadcast(20) });
    assert(forbidden is Forbidden && reconfirm is Reconfirm && expired is Reconfirm && foreign_target is Reconfirm && broadcasts_once); // checks admin_send_result with notifications::check_admin_send in admin_broadcast_requires_current_confirmation
}

pub fn check_command_replay() {
    proof { reveal_strlit("original"); reveal_strlit("changed"); }
    let identity = CommandIdentity { actor: "ada", operation: CommandOperation::Send, key: "k1" };
    let record = Some(CommandRecord { identity, payload: "original", item_id: "n7", expires_at: 40 });
    let replay = resolve_command_replay(identity, "original", record, 39);
    let conflict = resolve_command_replay(identity, "changed", record, 39);
    let expired = resolve_command_replay(identity, "original", record, 40);
    let withdraw = CommandIdentity { operation: CommandOperation::Withdraw, ..identity };
    let independent = resolve_command_replay(withdraw, "original", record, 39);
    let ghost original_item = match replay { CommandReplay::Original(item) => item@ == "n7"@, _ => false };
    assert(original_item && conflict is Conflict && expired is Fresh && independent is Fresh); // checks command_replay_result with notifications::check_command_replay in command_replay_returns_original_and_binds_payload
}

pub fn check_event_delivery() {
    let active = CommittedEvent::AgentTurnFinished { agent: "agt_a", position: 7, owner_away: false };
    let unattended = CommittedEvent::AgentTurnFailed { agent: "agt_a", position: 8, owner_away: true };
    let failed = CommittedEvent::SandboxFailed { sandbox: "sbx_b", position: 7 };
    let current = project_committed_event(active, "ada", false);
    let muted = project_committed_event(unattended, "ada", true);
    let agent = project_committed_event(unattended, "ada", false);
    let sandbox = project_committed_event(failed, "ben", false);
    assert(current is None && muted is None && agent is Some && agent->Some_0.event == unattended && agent->Some_0.recipient@ == "ada"@ && sandbox is Some && sandbox->Some_0.event == failed && sandbox->Some_0.recipient@ == "ben"@); // checks event_delivery_result with notifications::check_event_delivery in committed_events_keep_source_identity_and_respect_mutes
}

}

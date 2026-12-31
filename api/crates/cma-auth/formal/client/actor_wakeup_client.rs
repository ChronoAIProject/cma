use cma_auth::{actor_rules::{actor_record_checks, actor_record_key_matches, ActorRecordCheck, actor_sender_field_allowed, actor_sender_identity_allowed, ActorOriginFacts, actor_confirmation_action, actor_confirmation_entry, actor_confirmation_window, ActorActivation, ActorAuthority, ActorConfirmationAction, ActorConfirmationEntry, ActorGrantScope}, actor_wakeup_rules::*};
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

verus! {

pub fn check_due_at(note: &ActorWakeup) {
    let due = note.due_at();
    assert(match &note.state { ActorWakeupState::Claimed { lease_until, .. } => due == Some(*lease_until), _ => true }); // checks wakeup_due_time as actor-wakeup-wakeup_due_time with check_due_at in actor_wakeup::wakeup_claim_checks_exact_due_time_and_live_row
    assert(match &note.state { ActorWakeupState::Pending { retry_at } => due == Some(*retry_at), _ => true });
    assert(note.state is Cancelled || note.state is Acknowledged ==> due is None);
}

pub fn check_actor(left: &ActorIdentity, right: &ActorIdentity) {
    let matches = wakeup_actor_matches(left, right);
    assert(left.platform@ != right.platform@ ==> !matches); // checks wakeup_actor_identity as actor-wakeup-wakeup_actor_identity with check_actor in actor_wakeup::wakeup_checks_retain_actor_and_origin_identity
    assert(matches ==> left.binding@ == right.binding@ && left.channel@ == right.channel@
        && left.conversation@ == right.conversation@ && left.actor@ == right.actor@);
}

pub fn check_authority(
    current: &ActorAuthority, current_actor: &ActorIdentity,
    prior: &ActorAuthority, prior_actor: &ActorIdentity,
) {
    let same = wakeup_authority_matches(current, current_actor, prior, prior_actor);
    assert(current_actor.actor@ != prior_actor.actor@ ==> !same); // checks wakeup_authority_rule as actor-wakeup-wakeup_authority_rule with check_authority in actor_wakeup::wakeup_checks_retain_actor_and_origin_identity
    assert(current.revoked || prior.revoked ==> !same);
}

pub fn check_custody(current: &WakeupCustody, issued: &WakeupCustody) {
    let matches = wakeup_custody_matches(current, issued);
    assert(current.incarnation@ != issued.incarnation@ ==> !matches); // checks wakeup_custody_identity as actor-wakeup-wakeup_custody_identity with check_custody in actor_wakeup::wakeup_checks_retain_actor_and_origin_identity
    assert(matches ==> current.origin.source_event@ == issued.origin.source_event@);
}

pub fn check_reference(grant: &str, notice: &str) {
    let result = wakeup_reference(Some("cma1"), Some("cont"), Some(grant), Some(notice), Some(""));
    assert(result is None); // checks wakeup_reference_parts as actor-wakeup-wakeup_reference_parts with check_reference in actor_wakeup::continuation_uses_exact_reference_and_live_ordinary_grant
    let no_extra = wakeup_reference(Some("cma1"), Some("cont"), Some(grant), Some(notice), None);
    assert(no_extra is Some ==> no_extra == Some((grant, notice)));
}

pub fn check_scope() {
    let ordinary = wakeup_continuation_scope(ActorGrantScope::OrdinaryCma);
    let management = wakeup_continuation_scope(ActorGrantScope::BotManagement);
    assert(ordinary && !management); // checks continuation_scope as actor-wakeup-continuation_scope with check_scope in actor_wakeup::continuation_uses_exact_reference_and_live_ordinary_grant
}

pub fn check_notification(wakeup: &ActorWakeup, notice: &str) {
    let result = wakeup_continuation_matches(wakeup, notice);
    assert(result ==> !(wakeup.state is Cancelled)); // checks continuation_notification as actor-wakeup-continuation_notification with check_notification in actor_wakeup::continuation_uses_exact_reference_and_live_ordinary_grant
    assert(result ==> wakeup.notification_id@ == notice@);
}

pub fn check_expiry() {
    let expired = wakeup_reply_is_live(10, 10);
    let live = wakeup_reply_is_live(11, 10);
    assert(!expired && live); // checks wakeup_live_reply as actor-wakeup-wakeup_live_reply with check_expiry in actor_wakeup::continuation_uses_exact_reference_and_live_ordinary_grant
}

pub fn check_read_limit() {
    let empty = wakeup_read_limit(0);
    let last = wakeup_read_limit(100);
    let over = wakeup_read_limit(101);
    assert(empty is None && last == Some(100) && over == Some(100)); // checks wakeup_read_limit_rule as actor-wakeup-wakeup_read_limit_rule with check_read_limit in actor_wakeup::wakeup_worker_limits_and_text_boundaries_are_exact
}

pub fn check_claim(wakeup: &ActorWakeup, notice: &str) {
    let revoked = wakeup_claim_due_at(wakeup, notice, true, true);
    assert(revoked is None); // checks wakeup_claim_time as actor-wakeup-wakeup_claim_time with check_claim in actor_wakeup::wakeup_claim_checks_exact_due_time_and_live_row
    let inactive = wakeup_claim_due_at(wakeup, notice, false, false);
    assert(inactive is None);
}

pub fn check_due_comparison() {
    let due = wakeup_is_due(10, 10);
    let early = wakeup_is_due(10, 9);
    assert(due && !early); // checks wakeup_due_now as actor-wakeup-wakeup_due_now with check_due_comparison in actor_wakeup::wakeup_claim_checks_exact_due_time_and_live_row
}

pub fn check_lease() {
    let low = wakeup_claimed("worker", 7, 9);
    let high = wakeup_claimed("worker", 7, 301);
    assert((low matches ActorWakeupState::Claimed { lease_until: 17, .. }) && (high matches ActorWakeupState::Claimed { lease_until: 307, .. })); // checks wakeup_lease_state as actor-wakeup-wakeup_lease_state with check_lease in actor_wakeup::wakeup_worker_limits_and_text_boundaries_are_exact
    assert(low matches ActorWakeupState::Claimed { holder, .. } && holder@ == "worker"@);
}

pub fn check_release() {
    let immediate = wakeup_released(7, 0);
    let high = wakeup_released(7, 301);
    assert((immediate matches ActorWakeupState::Pending { retry_at: 7 }) && (high matches ActorWakeupState::Pending { retry_at: 307 })); // checks wakeup_release_state as actor-wakeup-wakeup_release_state with check_release in actor_wakeup::wakeup_worker_limits_and_text_boundaries_are_exact
}

pub fn check_attempts() {
    let attempts = wakeup_attempts();
    assert(attempts == 4); // checks wakeup_attempt_budget as actor-wakeup-wakeup_attempt_budget with check_attempts in actor_wakeup::wakeup_worker_limits_and_text_boundaries_are_exact
}

pub fn check_revision() {
    let next = advance_wakeup_revision(7);
    assert(next == 8); // checks wakeup_next_revision as actor-wakeup-wakeup_next_revision with check_revision in actor_wakeup::wakeup_worker_limits_and_text_boundaries_are_exact
}

pub fn check_text(text: &str) {
    let accepted = valid_wakeup_text(WakeupText::Receipt, text);
    assert(text.spec_bytes().len() > 512 ==> !accepted); // checks wakeup_text_rule as actor-wakeup-wakeup_text_rule with check_text in actor_wakeup::wakeup_worker_limits_and_text_boundaries_are_exact
}

pub fn check_holder(text: &str) {
    let accepted = wakeup_holder_allowed(text);
    assert(text.spec_bytes().len() > 128 ==> !accepted); // checks wakeup_holder_rule as actor-wakeup-wakeup_holder_rule with check_holder in actor_wakeup::wakeup_worker_limits_and_text_boundaries_are_exact
}

pub fn check_acknowledgment(receipt: &str) {
    let next = wakeup_acknowledgment(receipt);
    assert(match &next { Some(ActorWakeupState::Acknowledged { receipt: actual }) => actual@ == receipt@, None => true, _ => false }); // checks wakeup_acknowledgment_rule as actor-wakeup-wakeup_acknowledgment_rule with check_acknowledgment in actor_wakeup::wakeup_worker_limits_and_text_boundaries_are_exact
}

pub fn check_same_state(left: &ActorWakeupState, right: &ActorWakeupState) {
    let same = wakeup_same_state(left, right);
    assert(match (left, right) { (ActorWakeupState::Acknowledged { receipt: a }, ActorWakeupState::Acknowledged { receipt: b }) => a@ != b@ ==> !same, _ => true }); // checks wakeup_equal_state as actor-wakeup-wakeup_equal_state with check_same_state in actor_wakeup::lease_changes_require_exact_notification_holder_and_expiry
}

pub fn check_change(wakeup: &ActorWakeup, notice: &str, holder: &str, next: &ActorWakeupState) {
    let change = wakeup_change(wakeup, notice, holder, next);
    assert(wakeup.notification_id@ != notice@ ==> change is WrongNotification); // checks wakeup_change_rule as actor-wakeup-wakeup_change_rule with check_change in actor_wakeup::lease_changes_require_exact_notification_holder_and_expiry
    assert(match change {
        WakeupChange::CheckLease { expires_at } => match &wakeup.state {
            ActorWakeupState::Claimed { holder: actual, lease_until } =>
                actual@ == holder@ && expires_at == *lease_until,
            _ => false,
        },
        _ => true,
    });
}

pub fn check_actor_confirmation_entry(
    subject: &cma_types::SubjectId, other: &cma_types::SubjectId, actor: &ActorIdentity,
) {
    let legacy = ActorAuthority {
        active: true, revoked: false, link_id: "link",
        subject: Some(subject), incarnation: Some("incarnation"),
        activation: &ActorActivation::LegacyChatProof,
    };
    let active = actor_confirmation_entry(&legacy, actor, actor, 9, 3, subject);
    let old_zero = actor_confirmation_entry(&legacy, actor, actor, 9, 0, subject);
    let future = actor_confirmation_entry(&legacy, actor, actor, 9, 10, subject);
    let personal = actor_confirmation_entry(&legacy, actor, actor, 9, 3, other);
    let pending = ActorAuthority { active: false, ..legacy };
    let exact = actor_confirmation_entry(&pending, actor, actor, 9, 9, subject);
    let stale = actor_confirmation_entry(&pending, actor, actor, 9, 8, subject);
    let browser = ActorAuthority { activation: &ActorActivation::BrowserConsent, ..pending };
    let consent = actor_confirmation_entry(&browser, actor, actor, 9, 9, subject);
    assert(active is CheckActiveCode && old_zero is Refuse && future is Refuse && (subject.0@ != other.0@ ==> personal is Refuse) && exact is CheckPendingExpiry && stale is Refuse && consent is Refuse); // checks actor_confirmation_entry_rule as actor-wakeup-actor_confirmation_entry_rule with check_actor_confirmation_entry in actor_wakeup::actor_confirmation_keeps_sender_subject_and_revision
}

pub fn check_actor_confirmation_window(expires: u64, observed: u64, failures: u8) {
    let window = actor_confirmation_window(expires, observed, failures);
    let live = actor_confirmation_window(21, 20, 4);
    let equal = actor_confirmation_window(21, 21, 4);
    let exhausted = actor_confirmation_window(21, 20, 5);
    assert((window <==> observed < expires && failures < 5) && live && !equal && !exhausted); // checks actor_confirmation_window_rule as actor-wakeup-actor_confirmation_window_rule with check_actor_confirmation_window in actor_wakeup::actor_confirmation_requires_strict_expiry_and_attempt_room
}

pub fn check_actor_confirmation_action() {
    use ActorConfirmationEntry::{CheckActiveCode, CheckPendingExpiry};
    let reused = actor_confirmation_action(CheckActiveCode, Some("one"), Some("one"), 9, 4);
    let refused = actor_confirmation_action(CheckActiveCode, Some("one"), Some("other"), 9, 4);
    let activated = actor_confirmation_action(CheckPendingExpiry, Some("one"), Some("one"), 9, 4);
    let spent = actor_confirmation_action(CheckPendingExpiry, None, None, 9, 4);
    assert(reused is ReuseAfterCustody && refused is Refuse && activated == ActorConfirmationAction::ActivateAfterCustody { revision: 10 } && spent == ActorConfirmationAction::RecordFailure { revision: 10, failures: 5 }); // checks actor_confirmation_action_rule as actor-wakeup-actor_confirmation_action_rule with check_actor_confirmation_action in actor_wakeup::actor_confirmation_preserves_custody_and_writes_once
}

pub fn check_actor_sender_field(value: &str, limit: usize) {
    let actual = actor_sender_field_allowed(value, limit);
    let fit = actor_sender_field_allowed("actor", 5);
    let oversized = actor_sender_field_allowed("actor", 4);
    let control = actor_sender_field_allowed("a\n", 5);
    proof {
        reveal_strlit("actor");
        reveal_strlit("a\n");
        assert("actor".spec_bytes().len() == 5) by (compute);
        assert forall |i: int| 0 <= i < "actor"@.len()
            implies !(("actor"@[i] as u32) < 32 || 127 <= ("actor"@[i] as u32) <= 159) by {
            assert(i == 0 || i == 1 || i == 2 || i == 3 || i == 4);
        }
        assert("a\n"@[1] == '\n');
    }
    assert((actual ==> 0 < value.spec_bytes().len() <= limit) && fit && !oversized && !control); // checks actor_sender_field_rule as actor-wakeup-actor_sender_field_rule with check_actor_sender_field in actor_wakeup::actor_sender_limits_are_utf8_bytes_and_refuse_controls
}

pub fn check_actor_sender_identity(base: &ActorIdentity) {
    let complete = ActorIdentity { binding: "id", channel: "id", conversation: "id", actor: "id", platform: "id" };
    let no_platform = ActorIdentity { platform: "", ..complete };
    let accepted = actor_sender_identity_allowed(&complete);
    let refused = actor_sender_identity_allowed(&no_platform);
    let observed = actor_sender_identity_allowed(base);
    proof {
        reveal_strlit("id");
        reveal_strlit("");
        assert("id".spec_bytes().len() == 2) by (compute);
        assert("".spec_bytes().len() == 0) by (compute);
        assert forall |i: int| 0 <= i < "id"@.len()
            implies !(("id"@[i] as u32) < 32 || 127 <= ("id"@[i] as u32) <= 159) by {
            assert(i == 0 || i == 1);
        }
    }
    assert(accepted && !refused && (observed ==> base.platform.spec_bytes().len() <= 32)); // checks actor_sender_identity_rule as actor-wakeup-actor_sender_identity_rule with check_actor_sender_identity in actor_wakeup::actor_sender_uses_all_fields_and_the_platform_limit
}

pub fn check_actor_origin_source(facts: &ActorOriginFacts) {
    use cma_types::StoreError;
    let refused = facts.validate_after_source(Err(7u64));
    let accepted = facts.validate_after_source(Ok::<(), u64>(()));
    assert((refused matches Err(StoreError::Unavailable(message)) && message@ == "actor link store is unavailable"@) && (accepted is Ok ==> facts.binding_generation > 0)); // checks actor_origin_source_rule as actor-wakeup-actor_origin_source_rule with check_actor_origin_source in actor_wakeup::actor_origin_preserves_source_refusal_priority
}

pub fn check_actor_record_key(stored: &str, derived: &str) {
    let actual = actor_record_key_matches(stored, derived);
    let equal = actor_record_key_matches("digest", "digest");
    let different = actor_record_key_matches("digest", "Digest");
    assert((actual <==> stored@ == derived@) && equal && !different); // checks actor_record_key_rule as actor-wakeup-actor_record_key_rule with check_actor_record_key in actor_wakeup::actor_record_key_matches_the_original_derived_key
}

pub fn check_actor_record_checks(origin: Option<u64>, consent: Option<u64>, wakeup: Option<u64>) {
    let actual = actor_record_checks(origin, consent, wakeup);
    let all = actor_record_checks(Some(3u64), Some(5u64), Some(7u64));
    let gap = actor_record_checks(None::<u64>, Some(5u64), None::<u64>);
    assert((actual@[0] matches Some(ActorRecordCheck::Origin(value)) ==> origin == Some(value)) && all@[0] == Some(ActorRecordCheck::Origin(3u64)) && all@[1] == Some(ActorRecordCheck::Consent(5u64)) && all@[2] == Some(ActorRecordCheck::Wakeup(7u64)) && gap@[0] is None && gap@[1] == Some(ActorRecordCheck::Consent(5u64)) && gap@[2] is None); // checks actor_record_checks_rule as actor-wakeup-actor_record_checks_rule with check_actor_record_checks in actor_wakeup::actor_record_orders_the_original_optional_evidence
}

}

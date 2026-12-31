use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn wakeup_due_time(state: &ActorWakeupState) -> Option<u64> {
    match state {
        ActorWakeupState::Pending { retry_at } => Some(*retry_at),
        ActorWakeupState::Claimed { lease_until, .. } => Some(*lease_until),
        _ => None,
    }
}

pub open spec fn wakeup_actor_identity(left: &ActorIdentity, right: &ActorIdentity) -> bool {
    left.binding@ == right.binding@ && left.channel@ == right.channel@
        && left.conversation@ == right.conversation@ && left.actor@ == right.actor@
        && left.platform@ == right.platform@
}

pub open spec fn wakeup_authority_rule(
    current: &ActorAuthority, current_actor: &ActorIdentity,
    prior: &ActorAuthority, prior_actor: &ActorIdentity, result: bool,
) -> bool {
    crate::actor_rules::same_actor_authority_rule(
        current, prior, wakeup_actor_identity(current_actor, prior_actor), result,
    )
}

pub open spec fn wakeup_custody_identity(current: &WakeupCustody, issued: &WakeupCustody) -> bool {
    let left = current.origin;
    let right = issued.origin;
    wakeup_actor_identity(&current.actor, &issued.actor)
        && current.subject@ == issued.subject@ && current.incarnation@ == issued.incarnation@
        && left.binding_generation == right.binding_generation
        && left.provider_conversation@ == right.provider_conversation@
        && left.agent@ == right.agent@ && left.worktree@ == right.worktree@
        && crate::actor_rules::optional_text_agrees(left.source_provider_conversation, right.source_provider_conversation)
        && left.source@ == right.source@ && left.source_conversation@ == right.source_conversation@
        && left.source_event@ == right.source_event@ && left.source_reference@ == right.source_reference@
        && left.reply_target@ == right.reply_target@ && left.reply_expires_at == right.reply_expires_at
}

pub open spec fn lowercase_hex(byte: u8) -> bool {
    b'0' <= byte <= b'9' || b'a' <= byte <= b'f'
}

pub open spec fn wakeup_reference_parts(
    namespace: Option<&str>, kind: Option<&str>, grant: Option<&str>,
    notification: Option<&str>, extra: Option<&str>, result: Option<(&str, &str)>,
) -> bool {
    let valid = match (namespace, kind, grant, notification, extra) {
        (Some(namespace), Some(kind), Some(grant), Some(notification), None) => {
            let bytes = notification.spec_bytes();
            namespace@ == "cma1"@ && kind@ == "cont"@ && crate::actor_rules::actor_opaque_id(grant)
                && bytes.len() == 64
                && forall |i: int| 0 <= i < bytes.len() ==> lowercase_hex(#[trigger] bytes[i])
        },
        _ => false,
    };
    match result {
        None => !valid,
        Some((id, note)) => valid && grant == Some(id) && notification == Some(note),
    }
}

pub open spec fn continuation_scope(scope: ActorGrantScope) -> bool {
    scope is OrdinaryCma
}

pub open spec fn continuation_notification(wakeup: &ActorWakeup, notification: &str) -> bool {
    wakeup.notification_id@ == notification@ && !(wakeup.state is Cancelled)
}

pub open spec fn wakeup_live_reply(expires_at: u64, now: u64) -> bool {
    now < expires_at
}

pub open spec fn wakeup_read_limit_rule(requested: usize, result: Option<usize>) -> bool {
    match result {
        None => requested == 0,
        Some(count) => requested > 0 && count == if requested > 100 { 100 } else { requested },
    }
}

pub open spec fn wakeup_claim_time(
    wakeup: &ActorWakeup, notification: &str, active: bool, revoked: bool,
) -> Option<u64> {
    if active && !revoked && wakeup.notification_id@ == notification@ {
        wakeup_due_time(&wakeup.state)
    } else {
        None
    }
}

pub open spec fn wakeup_due_now(due: u64, now: u64) -> bool {
    now >= due
}

pub open spec fn wakeup_timestamp_has_room(now: u64) -> bool {
    now <= u64::MAX - 300
}

pub open spec fn wakeup_lease_state(
    holder: &str, now: u64, requested: u64, result: &ActorWakeupState,
) -> bool {
    let duration = if requested < 10 { 10 } else if requested > 300 { 300 } else { requested };
    match result {
        ActorWakeupState::Claimed { holder: actual, lease_until } =>
            actual@ == holder@ && *lease_until as int == now as int + duration as int,
        _ => false,
    }
}

pub open spec fn wakeup_release_state(now: u64, requested: u64, result: &ActorWakeupState) -> bool {
    let duration = if requested > 300 { 300 } else { requested };
    match result {
        ActorWakeupState::Pending { retry_at } => *retry_at as int == now as int + duration as int,
        _ => false,
    }
}

pub open spec fn wakeup_attempt_budget() -> u8 {
    4
}

pub open spec fn wakeup_stored_revision(revision: u64) -> bool {
    revision <= 9_223_372_036_854_775_807
}

pub open spec fn wakeup_next_revision(revision: u64, next: u64) -> bool {
    next as int == revision as int + 1
}

pub open spec fn wakeup_scalar_allowed(scalar: char) -> bool {
    let code = scalar as u32;
    !(code < 32 || (127 <= code && code <= 159))
}

pub open spec fn wakeup_text_size_rule(kind: WakeupText, text: &str) -> bool {
    let limit = if kind is Holder { 128int } else { 512int };
    0 < text.spec_bytes().len() <= limit
}

pub open spec fn wakeup_clean_prefix(text: Seq<char>, remaining: Seq<char>) -> bool {
    let consumed = text.len() - remaining.len();
    &&& consumed >= 0
    &&& remaining =~= text.skip(consumed)
    &&& forall |i: int| 0 <= i < consumed ==> wakeup_scalar_allowed(#[trigger] text[i])
}

pub open spec fn wakeup_text_rule(kind: WakeupText, text: &str) -> bool {
    wakeup_text_size_rule(kind, text)
        && forall |i: int| 0 <= i < text@.len() ==> wakeup_scalar_allowed(#[trigger] text@[i])
}

pub open spec fn wakeup_holder_rule(holder: &str) -> bool {
    wakeup_text_rule(WakeupText::Holder, holder)
}

pub open spec fn wakeup_acknowledgment_rule(receipt: &str, result: &Option<ActorWakeupState>) -> bool {
    let valid = wakeup_text_rule(WakeupText::Receipt, receipt);
    match result {
        None => !valid,
        Some(ActorWakeupState::Acknowledged { receipt: actual }) =>
            valid && actual@ == receipt@,
        _ => false,
    }
}

pub open spec fn wakeup_equal_state(left: &ActorWakeupState, right: &ActorWakeupState) -> bool {
    match (left, right) {
        (ActorWakeupState::Pending { retry_at: left }, ActorWakeupState::Pending { retry_at: right }) => left == right,
        (
            ActorWakeupState::Claimed { holder: left, lease_until: left_until },
            ActorWakeupState::Claimed { holder: right, lease_until: right_until },
        ) => left@ == right@ && left_until == right_until,
        (ActorWakeupState::Acknowledged { receipt: left }, ActorWakeupState::Acknowledged { receipt: right }) => left@ == right@,
        (ActorWakeupState::Cancelled, ActorWakeupState::Cancelled) => true,
        _ => false,
    }
}

pub open spec fn wakeup_change_rule(
    wakeup: &ActorWakeup, notification: &str, lease_holder: &str,
    next: &ActorWakeupState, result: WakeupChange,
) -> bool {
    if wakeup.notification_id@ != notification@ {
        result is WrongNotification
    } else if wakeup_equal_state(&wakeup.state, next) {
        result is AlreadyApplied
    } else {
        match &wakeup.state {
            ActorWakeupState::Claimed { holder, lease_until } =>
                if holder@ == lease_holder@ { result == WakeupChange::CheckLease { expires_at: *lease_until } }
                else { result is Conflict },
            _ => result is Conflict,
        }
    }
}

}

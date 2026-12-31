//! Decisions over retained actor-link wakeup evidence.

use crate::actor_rules::{opaque, ActorAuthority, ActorGrantScope};
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("actor_wakeup_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum ActorWakeupState {
    Pending { retry_at: u64 },
    Claimed { holder: String, lease_until: u64 },
    Acknowledged { receipt: String },
    Cancelled,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ActorWakeup {
    pub notification_id: String,
    pub state: ActorWakeupState,
}

impl ActorWakeup {
    // Rule — Only pending and claimed wakeups expose their exact due timestamp.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == wakeup_due_time(&self.state)))]
    pub fn due_at(&self) -> Option<u64> {
        match &self.state {
            ActorWakeupState::Pending { retry_at } => Some(*retry_at),
            ActorWakeupState::Claimed { lease_until, .. } => Some(*lease_until),
            ActorWakeupState::Acknowledged { .. } | ActorWakeupState::Cancelled => None,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ActorIdentity<'a> {
    pub binding: &'a str,
    pub channel: &'a str,
    pub conversation: &'a str,
    pub actor: &'a str,
    pub platform: &'a str,
}

// Rule — Actor custody uses the entire authenticated sender identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == wakeup_actor_identity(left, right)))]
pub fn wakeup_actor_matches(left: &ActorIdentity<'_>, right: &ActorIdentity<'_>) -> bool {
    left.binding == right.binding
        && left.channel == right.channel
        && left.conversation == right.conversation
        && left.actor == right.actor
        && left.platform == right.platform
}

// Rule — A recheck must retain both live authorities and the exact authenticated sender.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures wakeup_authority_rule(current, current_actor, prior, prior_actor, result)))]
pub fn wakeup_authority_matches(
    current: &ActorAuthority<'_>,
    current_actor: &ActorIdentity<'_>,
    prior: &ActorAuthority<'_>,
    prior_actor: &ActorIdentity<'_>,
) -> bool {
    current.same_active(prior, wakeup_actor_matches(current_actor, prior_actor))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OriginIdentity<'a> {
    pub binding_generation: u64,
    pub provider_conversation: &'a str,
    pub agent: &'a str,
    pub worktree: &'a str,
    pub source_provider_conversation: Option<&'a str>,
    pub source: &'a str,
    pub source_conversation: &'a str,
    pub source_event: &'a str,
    pub source_reference: &'a str,
    pub reply_target: &'a str,
    pub reply_expires_at: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WakeupCustody<'a> {
    pub actor: ActorIdentity<'a>,
    pub subject: &'a str,
    pub incarnation: &'a str,
    pub origin: OriginIdentity<'a>,
}

// Rule — A lease transition is scoped to the exact retained actor, subject, incarnation and origin metadata.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == wakeup_custody_identity(current, issued)))]
pub fn wakeup_custody_matches(current: &WakeupCustody<'_>, issued: &WakeupCustody<'_>) -> bool {
    let left = &current.origin;
    let right = &issued.origin;
    wakeup_actor_matches(&current.actor, &issued.actor)
        && current.subject == issued.subject
        && current.incarnation == issued.incarnation
        && left.binding_generation == right.binding_generation
        && left.provider_conversation == right.provider_conversation
        && left.agent == right.agent
        && left.worktree == right.worktree
        && match (
            left.source_provider_conversation,
            right.source_provider_conversation,
        ) {
            (Some(left), Some(right)) => left == right,
            (None, None) => true,
            _ => false,
        }
        && left.source == right.source
        && left.source_conversation == right.source_conversation
        && left.source_event == right.source_event
        && left.source_reference == right.source_reference
        && left.reply_target == right.reply_target
        && left.reply_expires_at == right.reply_expires_at
}

// Rule — Recover the two original IDs only from exactly four continuation components.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures wakeup_reference_parts(namespace, kind, grant, notification, extra, result)))]
pub fn wakeup_reference<'a>(
    namespace: Option<&str>,
    kind: Option<&str>,
    grant: Option<&'a str>,
    notification: Option<&'a str>,
    extra: Option<&str>,
) -> Option<(&'a str, &'a str)> {
    let (Some(namespace), Some(kind), Some(grant), Some(notification), None) =
        (namespace, kind, grant, notification, extra)
    else {
        return None;
    };
    if namespace != "cma1" || kind != "cont" || !opaque(grant) {
        return None;
    }
    let bytes = notification.as_bytes();
    if bytes.len() != 64 || !bytes.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(valid: bool => ensures valid == lowercase_hex(*byte)))]
        |byte| byte.is_ascii_digit() || matches!(*byte, b'a'..=b'f'),
    ) {
        return None;
    }
    Some((grant, notification))
}

// Rule — Only ordinary CMA grants can use a continuation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == continuation_scope(scope)))]
pub fn wakeup_continuation_scope(scope: ActorGrantScope) -> bool {
    matches!(scope, ActorGrantScope::OrdinaryCma)
}

// Rule — The notification must be the exact retained item and must remain uncancelled.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == continuation_notification(wakeup, notification)))]
pub fn wakeup_continuation_matches(wakeup: &ActorWakeup, notification: &str) -> bool {
    wakeup.notification_id.as_str() == notification
        && !matches!(&wakeup.state, ActorWakeupState::Cancelled)
}

// Rule — Reply custody ends exactly at its expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == wakeup_live_reply(expires_at, now)))]
pub fn wakeup_reply_is_live(expires_at: u64, now: u64) -> bool {
    now < expires_at
}

// Rule — An empty wakeup request reads nothing and nonempty requests read at most 100 rows.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures wakeup_read_limit_rule(requested, result)))]
pub fn wakeup_read_limit(requested: usize) -> Option<usize> {
    if requested == 0 {
        None
    } else {
        Some(requested.min(100))
    }
}

// Rule — Expose only the actual due timestamp of the requested notification on a live link.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == wakeup_claim_time(wakeup, notification, active, revoked)))]
pub fn wakeup_claim_due_at(
    wakeup: &ActorWakeup,
    notification: &str,
    active: bool,
    revoked: bool,
) -> Option<u64> {
    if wakeup.notification_id.as_str() != notification || revoked || !active {
        return None;
    }
    wakeup.due_at()
}

// Rule — A worker can read or claim at the due second, including an expired lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == wakeup_due_now(due, now)))]
pub fn wakeup_is_due(due: u64, now: u64) -> bool {
    due <= now
}

// Rule — A claim or renewal retains the given holder and bounds its lease to 10 through 300 seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires wakeup_timestamp_has_room(now), ensures wakeup_lease_state(holder, now, requested, &result)))]
pub fn wakeup_claimed(holder: &str, now: u64, requested: u64) -> ActorWakeupState {
    ActorWakeupState::Claimed {
        holder: holder.to_string(),
        lease_until: now + requested.clamp(10, 300),
    }
}

// Rule — Release sets the exact retry time, with the original delay capped at 300 seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires wakeup_timestamp_has_room(now), ensures wakeup_release_state(now, requested, &result)))]
pub fn wakeup_released(now: u64, requested: u64) -> ActorWakeupState {
    ActorWakeupState::Pending {
        retry_at: now + requested.min(300),
    }
}

// Rule — A conflicting wakeup compare-and-swap may be attempted at most four times.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == wakeup_attempt_budget()))]
pub fn wakeup_attempts() -> u8 {
    4
}

// Rule — Advance a revision read through the validated actor-link record exactly once.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires wakeup_stored_revision(revision), ensures wakeup_next_revision(revision, result)))]
pub fn advance_wakeup_revision(revision: u64) -> u64 {
    revision + 1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WakeupText {
    Holder,
    Receipt,
}

// Rule — Reject empty text, overlong UTF-8 and every Unicode control scalar.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == wakeup_text_rule(kind, text)))]
pub fn valid_wakeup_text(kind: WakeupText, text: &str) -> bool {
    let limit = match kind {
        WakeupText::Holder => 128,
        WakeupText::Receipt => 512,
    };
    let bytes = text.as_bytes();
    if bytes.is_empty() || bytes.len() > limit {
        return false;
    }
    let mut scalars = text.chars();
    #[cfg_attr(
        verus_keep_ghost,
        verus_spec(
            invariant
                wakeup_text_size_rule(kind, text),
                wakeup_clean_prefix(text@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars)),
            decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars).len()
        )
    )]
    loop {
        let Some(scalar) = scalars.next() else {
            return true;
        };
        if matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}') {
            return false;
        }
    }
}

// Rule — Check the caller's holder under the exact holder bound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == wakeup_holder_rule(holder)))]
pub fn wakeup_holder_allowed(holder: &str) -> bool {
    valid_wakeup_text(WakeupText::Holder, holder)
}

// Rule — A valid receipt produces the acknowledged state with the receipt copied verbatim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures wakeup_acknowledgment_rule(receipt, &result)))]
pub fn wakeup_acknowledgment(receipt: &str) -> Option<ActorWakeupState> {
    if !valid_wakeup_text(WakeupText::Receipt, receipt) {
        return None;
    }
    Some(ActorWakeupState::Acknowledged {
        receipt: receipt.to_string(),
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WakeupChange {
    AlreadyApplied,
    CheckLease { expires_at: u64 },
    Conflict,
    WrongNotification,
}

// Rule — Preserve idempotence for full state equality, including the holder and deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == wakeup_equal_state(left, right)))]
pub fn wakeup_same_state(left: &ActorWakeupState, right: &ActorWakeupState) -> bool {
    match (left, right) {
        (
            ActorWakeupState::Pending { retry_at: left },
            ActorWakeupState::Pending { retry_at: right },
        ) => left == right,
        (
            ActorWakeupState::Claimed {
                holder: left,
                lease_until: left_until,
            },
            ActorWakeupState::Claimed {
                holder: right,
                lease_until: right_until,
            },
        ) => left.as_str() == right.as_str() && left_until == right_until,
        (
            ActorWakeupState::Acknowledged { receipt: left },
            ActorWakeupState::Acknowledged { receipt: right },
        ) => left.as_str() == right.as_str(),
        (ActorWakeupState::Cancelled, ActorWakeupState::Cancelled) => true,
        _ => false,
    }
}

// Rule — Refuse the wrong notification before idempotence. Only the exact lease holder may proceed to its expiry check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures wakeup_change_rule(wakeup, notification, lease_holder, next, result)))]
pub fn wakeup_change(
    wakeup: &ActorWakeup,
    notification: &str,
    lease_holder: &str,
    next: &ActorWakeupState,
) -> WakeupChange {
    if wakeup.notification_id.as_str() != notification {
        return WakeupChange::WrongNotification;
    }
    if wakeup_same_state(&wakeup.state, next) {
        return WakeupChange::AlreadyApplied;
    }
    match &wakeup.state {
        ActorWakeupState::Claimed {
            holder,
            lease_until,
        } if holder.as_str() == lease_holder => WakeupChange::CheckLease {
            expires_at: *lease_until,
        },
        _ => WakeupChange::Conflict,
    }
}

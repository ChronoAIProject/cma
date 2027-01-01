//! Exact owner evidence for a replacement live subscription.

use std::time::Duration;
use tokio::time::Instant;

use layer2_core::{
    agent_ownership::OwnershipToken,
    sandbox::{AgentLiveAttachment, AgentLiveInterruption, AgentLiveSubscription},
};

use crate::live_attachment_rules::{
    attachment_lease_check, attachment_online, successor_admission, AttachmentLeaseCheck,
    SuccessorAdmission,
};

// formal: core — Observe currency before readiness, on the same attachment. | live_attachment_rules::attachment_online
fn online(attachment: &AgentLiveAttachment) -> bool {
    let current = attachment.authority().is_current();
    let ready = current.then(|| attachment.coordinator().is_ready());
    attachment_online(current, ready)
}

// formal: core — The exact Agent and protocol need a strictly newer epoch before authority and readiness are observed in order. | live_attachment_rules::successor_admission
fn succeeds(attachment: &AgentLiveAttachment, interruption: &AgentLiveInterruption) -> bool {
    let owner = attachment.owner();
    let previous = (
        interruption.owner.agent_id.as_str(),
        interruption.owner.epoch,
        interruption.owner.protocol,
    );
    let next = (owner.agent_id.as_str(), owner.epoch, owner.protocol);
    if successor_admission(previous, next, None, None) != SuccessorAdmission::ObserveAuthority {
        return false;
    }
    let authority = Some(attachment.authority().is_current());
    if successor_admission(previous, next, authority, None)
        != SuccessorAdmission::ObserveCoordinator
    {
        return false;
    }
    let coordinator = Some(attachment.coordinator().is_ready());
    successor_admission(previous, next, authority, coordinator) == SuccessorAdmission::Replace
}

/// Recheck the exact owner and member after the authorized head read.
/// The read can shorten the usable lifetime but cannot renew authority.
// formal: core — Open the lease read only for a current attachment, and recheck currency and readiness only before the strict captured deadline. | live_attachment_rules::attachment_lease_check
pub async fn confirm(attachment: &AgentLiveAttachment) -> bool {
    if !online(attachment) {
        return false;
    }
    let started = Instant::now();
    let Ok(remaining) = attachment
        .coordinator()
        .store
        .live_lease_remaining_ms(attachment.owner())
        .await
    else {
        return false;
    };
    let remaining_ns = started
        .checked_add(Duration::from_millis(remaining))
        .and_then(|deadline| deadline.checked_duration_since(Instant::now()))
        .map(|duration| duration.as_nanos());
    if attachment_lease_check(remaining_ns, None, None) != AttachmentLeaseCheck::ObserveAuthority {
        return false;
    }
    let current = Some(attachment.authority().is_current());
    if attachment_lease_check(remaining_ns, current, None)
        != AttachmentLeaseCheck::ObserveCoordinator
    {
        return false;
    }
    let ready = Some(attachment.coordinator().is_ready());
    attachment_lease_check(remaining_ns, current, ready) == AttachmentLeaseCheck::Confirm
}

// formal: core — Return the original token only for the checked current attachment. | live_attachment_rules::attachment_online
pub fn attached_owner(lane: &AgentLiveSubscription) -> Option<OwnershipToken> {
    let attachment = lane.attachment()?;
    attachment
        .as_ref()
        .filter(|attachment| online(attachment))
        .map(|attachment| attachment.owner().clone())
}

// formal: core — Wait for the same lane's first eligible replacement, preserving absence on channel close. | live_attachment_rules::successor_admission
pub async fn successor(
    lane: &mut AgentLiveSubscription,
    interruption: &AgentLiveInterruption,
) -> Option<AgentLiveAttachment> {
    lane.wait_for_attachment(|value| {
        value
            .as_ref()
            .is_some_and(|value| succeeds(value, interruption))
    })
    .await
}

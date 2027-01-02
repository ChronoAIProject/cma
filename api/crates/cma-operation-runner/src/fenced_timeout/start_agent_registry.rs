//! Process-local owner selection at the Agent runtime registry.

use crate::ownership::{same_owner, OwnerIdentity};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("start_agent_registry_spec.rs");

/// Rule — Use the task's owner for its own Agent when registry ownership is configured.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures registry_owner_for_target_result(configured, target, observed, selected),
))]
pub fn registry_owner_for_target<'a, Owner>(
    configured: bool,
    target: &str,
    observed: Option<(&str, &'a Owner)>,
) -> Option<&'a Owner> {
    match observed {
        Some((agent, owner)) if configured && agent == target => Some(owner),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RegistryWatermark {
    pub generation: u64,
    pub fence: u64,
    pub fenced: bool,
}

/// Rule — Reject an older watermark, including an equal fence after it was
/// fenced. Both incoming authority coordinates must be nonzero.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures registry_watermark_result(generation, fence, watermark, accepted),
))]
pub fn registry_watermark_admits(
    generation: u64,
    fence: u64,
    watermark: Option<RegistryWatermark>,
) -> bool {
    generation != 0
        && fence != 0
        && !matches!(watermark, Some(mark) if generation < mark.generation
            || (generation == mark.generation && (fence < mark.fence
                || (fence == mark.fence && mark.fenced))))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RegistryAttachmentTarget<'a> {
    pub conversation: &'a str,
    pub generation: u64,
    pub fence: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistryReplacement {
    Stale,
    DifferentConversation,
    Earlier,
    Exact,
}

/// Rule — Existing higher authority is refused first, then a different
/// conversation at the same generation. Only equal authority can reuse an entry.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures registry_replacement_result(existing, requested, step),
))]
pub fn registry_replacement(
    existing: RegistryAttachmentTarget<'_>,
    requested: RegistryAttachmentTarget<'_>,
) -> RegistryReplacement {
    use RegistryReplacement::*;
    if existing.generation > requested.generation
        || (existing.generation == requested.generation && existing.fence > requested.fence)
    {
        Stale
    } else if existing.generation == requested.generation
        && existing.conversation != requested.conversation
    {
        DifferentConversation
    } else if existing.generation == requested.generation && existing.fence == requested.fence {
        Exact
    } else {
        Earlier
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistryRecordingAction {
    ReadIncoming,
    ReadRecording,
    ReadExisting,
    Reuse,
    Continue,
    Stale,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RegistryRecording<'a> {
    pub existing: Option<OwnerIdentity<'a>>,
    pub incoming: Option<OwnerIdentity<'a>>,
    pub incoming_current: Option<bool>,
    pub existing_current: Option<bool>,
    pub same_instance: bool,
    pub reuse_allowed: bool,
    pub recording: Option<(bool, bool)>,
}

/// Rule — Match the owner of an equal-fence entry before reusing its live
/// recorder. A foreign recorder can be replaced only after its authority is
/// observed expired and its identity differs from the incoming owner.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures registry_recording_result(observed, action),
))]
pub fn registry_recording_action(observed: RegistryRecording<'_>) -> RegistryRecordingAction {
    use RegistryRecordingAction::*;
    let reusable = observed.reuse_allowed && matches!(observed.recording, Some((true, true)));
    let Some(incoming) = observed.incoming else {
        return if observed.existing.is_some() || !observed.reuse_allowed {
            Stale
        } else if observed.recording.is_none() {
            ReadRecording
        } else if reusable {
            Reuse
        } else {
            Continue
        };
    };
    match observed.incoming_current {
        None => return ReadIncoming,
        Some(false) => return Stale,
        Some(true) => {}
    }
    let Some(existing) = observed.existing else {
        return Continue;
    };
    if observed.recording.is_none() {
        return ReadRecording;
    }
    if observed.same_instance {
        return if reusable { Reuse } else { Continue };
    }
    match observed.existing_current {
        None => ReadExisting,
        Some(current) if current || same_owner(existing, incoming) => Stale,
        Some(_) => Continue,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistryAttachOwner {
    Unowned,
    ReadAuthority,
    ReadCurrent,
    ReadCoordinator,
    Owned,
    Stale,
}

/// Rule — A configured registry only attaches under the live local receiver
/// for the same Agent and member. Coordinator readiness is read last.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures registry_attach_owner_result(member, target, owner, current, ready, step),
))]
pub fn registry_attach_owner(
    member: Option<&str>,
    target: &str,
    owner: Option<Option<OwnerIdentity<'_>>>,
    current: Option<bool>,
    ready: Option<bool>,
) -> RegistryAttachOwner {
    use RegistryAttachOwner::*;
    let Some(member) = member else {
        return Unowned;
    };
    match owner {
        None => return ReadAuthority,
        Some(Some(owner)) if owner.agent_id == target && owner.instance_id == member => {}
        Some(_) => return Stale,
    }
    match current {
        None => return ReadCurrent,
        Some(false) => return Stale,
        Some(true) => {}
    }
    match ready {
        None => ReadCoordinator,
        Some(true) => Owned,
        Some(false) => Stale,
    }
}

/// Rule — Activation and rollback must refer to the identical attachment,
/// including its local nonce even when the numbered fence is unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures registry_attachment_result(expected, observed, expected_nonce, observed_nonce, matches),
))]
pub fn registry_attachment_matches(
    expected: RegistryAttachmentTarget<'_>,
    observed: RegistryAttachmentTarget<'_>,
    expected_nonce: u64,
    observed_nonce: u64,
) -> bool {
    expected.conversation == observed.conversation
        && expected.generation == observed.generation
        && expected.fence == observed.fence
        && expected_nonce == observed_nonce
}

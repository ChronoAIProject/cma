#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionEnd {
    Recorder,
    ReconnectRequest,
}

#[cfg(verus_keep_ghost)]
include!("live_recovery_selection_spec.rs");

/// Exact writer loss allows verified reattachment at the current authority.
/// A target-only request fences the authority and a different writer is stale.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures reconnect_source_is(channel_matches, result),
))]
pub fn reconnect_source(channel_matches: Option<bool>) -> Option<ConnectionEnd> {
    match channel_matches {
        Some(true) => Some(ConnectionEnd::Recorder),
        Some(false) => None,
        None => Some(ConnectionEnd::ReconnectRequest),
    }
}

// Rule — Reconnect only the retained writer's exact conversation and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures reconnect_target_matches_rule(expected, retained, result),
))]
pub fn reconnect_target_matches(expected: (&str, u64), retained: (&str, u64)) -> bool {
    expected.0 == retained.0 && expected.1 == retained.1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AttachmentIdentity<'a> {
    pub conversation: &'a str,
    pub generation: u64,
    pub fence: u64,
    pub nonce: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum AttachmentSlot {
    Receipt,
    Published { visible: bool },
    Staged { activated: bool },
}

// Rule — Retire only the exact published attachment or the exact staged attachment still opening.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures live_recovery_attachment_rule(expected, retained, slot, result),
))]
pub fn live_recovery_attachment(
    expected: AttachmentIdentity<'_>,
    retained: AttachmentIdentity<'_>,
    slot: AttachmentSlot,
) -> bool {
    let eligible = match slot {
        AttachmentSlot::Receipt => true,
        AttachmentSlot::Published { visible } => visible,
        AttachmentSlot::Staged { activated } => !activated,
    };
    eligible
        && reconnect_target_matches(
            (expected.conversation, expected.generation),
            (retained.conversation, retained.generation),
        )
        && expected.fence == retained.fence
        && expected.nonce == retained.nonce
}

// Rule — Only the exact unfenced authority can publish connection loss.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures live_recovery_watermark_rule(generation, fence, watermark, result),
))]
pub fn live_recovery_watermark(generation: u64, fence: u64, watermark: Option<(u64, u64, bool)>) -> bool {
    matches!(watermark, Some((current_generation, current_fence, false))
        if current_generation == generation && current_fence == fence)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistryWatermarkOrder {
    Older,
    Same,
    Newer,
}

// Rule — An authority generation takes precedence over its fence in the same generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures registry_watermark_order_rule(candidate, retained, result),
))]
pub fn registry_watermark_order(
    candidate: (u64, u64),
    retained: (u64, u64),
) -> RegistryWatermarkOrder {
    use RegistryWatermarkOrder::*;
    if candidate.0 < retained.0 || (candidate.0 == retained.0 && candidate.1 < retained.1) {
        Older
    } else if candidate.0 == retained.0 && candidate.1 == retained.1 {
        Same
    } else {
        Newer
    }
}

// Rule — Admit only a positive authority above the retained watermark, or equal to an unfenced one.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures registry_authority_admitted_rule(candidate, watermark, result),
))]
pub fn registry_authority_admitted(candidate: (u64, u64), watermark: Option<(u64, u64, bool)>) -> bool {
    if candidate.0 == 0 || candidate.1 == 0 {
        return false;
    }
    let Some((generation, fence, fenced)) = watermark else {
        return true;
    };
    match registry_watermark_order(candidate, (generation, fence)) {
        RegistryWatermarkOrder::Older => false,
        RegistryWatermarkOrder::Same => !fenced,
        RegistryWatermarkOrder::Newer => true,
    }
}

// Rule — The fenced exception belongs to the recording that was lost at the same authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures lost_recording_rule(expected, watermark, result),
))]
pub fn lost_recording(
    expected: (&str, u64, u64),
    watermark: (Option<&str>, u64, u64, bool),
) -> bool {
    watermark.3
        && watermark.1 == expected.1
        && watermark.2 == expected.2
        && watermark.0 == Some(expected.0)
}

// Rule — No newer attachment can receive the loss notification for a missing publication.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures publication_lost_rule(published, staged, authority, watermark, result),
))]
pub fn publication_lost(
    published: bool,
    staged: bool,
    authority: (u64, u64),
    watermark: Option<(u64, u64, bool)>,
) -> bool {
    !published && !staged
        && matches!(watermark, Some((generation, fence, true))
            if generation == authority.0 && fence == authority.1)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistryReplacement {
    Stale,
    ConversationMismatch,
    Allowed,
}

// Rule — An older authority is stale. Within the same generation the conversation must match.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures registry_replacement_rule(candidate, retained, result),
))]
pub fn registry_replacement(
    candidate: (&str, u64, u64),
    retained: (&str, u64, u64),
) -> RegistryReplacement {
    if matches!(
        registry_watermark_order((candidate.1, candidate.2), (retained.1, retained.2)),
        RegistryWatermarkOrder::Older
    ) {
        RegistryReplacement::Stale
    } else if candidate.1 == retained.1 && candidate.0 != retained.0 {
        RegistryReplacement::ConversationMismatch
    } else {
        RegistryReplacement::Allowed
    }
}

// Rule — Remove a retained entry at or below the fence when the optional generation matches.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures registry_remove_fenced_rule(retained, generation, fence, result),
))]
pub fn registry_remove_fenced(retained: (u64, u64), generation: Option<u64>, fence: u64) -> bool {
    let matches_generation = match generation {
        Some(expected) => retained.0 == expected,
        None => true,
    };
    matches_generation && retained.1 <= fence
}

// Rule — Only a published entry from the exact conversation may resolve to the caller.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures published_connection_identity_rule(expected, retained, published, result),
))]
pub fn published_connection_identity(expected: &str, retained: &str, published: bool) -> bool {
    published && expected == retained
}

// Rule — A published target is available only with a live writer at its exact runtime coordinates.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures published_target_available_rule(expected, retained, published, writer, result),
))]
pub fn published_target_available(
    expected: (&str, u64),
    retained: (&str, u64),
    published: bool,
    writer: bool,
) -> bool {
    published && writer && reconnect_target_matches(expected, retained)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ExistingPublication {
    Active,
    Closed,
    InspectStaged,
}

// Rule — A matching published writer resolves the request before any staged entry is considered.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures existing_publication_rule(writer_open, result)))]
pub fn existing_publication(writer_open: Option<bool>) -> ExistingPublication {
    match writer_open {
        Some(true) => ExistingPublication::Active,
        Some(false) => ExistingPublication::Closed,
        None => ExistingPublication::InspectStaged,
    }
}

// Rule — Activate a staged writer only while its input is open and its task is observed unfinished.
#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures staged_publication_ready_rule(input_closed, task_finished, ready)))]
pub fn staged_publication_ready(input_closed: bool, task_finished: Option<bool>) -> bool {
    !input_closed && task_finished == Some(false)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RecoveryCandidateFields<'a> {
    pub agent: &'a str,
    pub sandbox: &'a str,
    pub conversation: &'a str,
    pub generation: u64,
    pub revision: u64,
    pub eligible: bool,
    pub active_work: bool,
    pub guidance_revision: u64,
    pub context_eligible: bool,
}

// Rule — A reread keeps the recovery candidate only when the complete observed record is unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures retained_recovery_candidate_rule(expected, observed, same)))]
pub fn retained_recovery_candidate(
    expected: RecoveryCandidateFields<'_>,
    observed: Option<RecoveryCandidateFields<'_>>,
) -> bool {
    let Some(observed) = observed else {
        return false;
    };
    expected.agent == observed.agent
        && expected.sandbox == observed.sandbox
        && reconnect_target_matches(
            (expected.conversation, expected.generation),
            (observed.conversation, observed.generation),
        )
        && expected.revision == observed.revision
        && expected.eligible == observed.eligible
        && expected.active_work == observed.active_work
        && expected.guidance_revision == observed.guidance_revision
        && expected.context_eligible == observed.context_eligible
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ReceiverObservation {
    Absent { staged: bool },
    StaleTarget,
    StaleOwner,
    Retained { published: bool, sender_open: bool },
}

// Rule — Report the first unresolved receiver reason, or no reason for an open published receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(reason => ensures unresolved_receiver_rule(observed, reason)))]
pub fn unresolved_receiver(observed: ReceiverObservation) -> Option<&'static str> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("missing_receiver");
        reveal_strlit("stale_target");
        reveal_strlit("stale_owner");
        reveal_strlit("unpublished");
        reveal_strlit("closed_sender");
    }
    match observed {
        ReceiverObservation::Absent { staged: true } => Some("unpublished"),
        ReceiverObservation::Absent { staged: false } => Some("missing_receiver"),
        ReceiverObservation::StaleTarget => Some("stale_target"),
        ReceiverObservation::StaleOwner => Some("stale_owner"),
        ReceiverObservation::Retained { published: false, .. } => Some("unpublished"),
        ReceiverObservation::Retained { sender_open: false, .. } => Some("closed_sender"),
        ReceiverObservation::Retained { .. } => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const DEMAND_PRUNE_THRESHOLD: usize = 1024;

// Rule — Prune expired attachment requests before insertion once the retained count reaches 1,024.
#[cfg_attr(verus_keep_ghost, verus_spec(prune => ensures prune_attachment_demand_rule(requested, prune)))]
pub fn prune_attachment_demand(requested: usize) -> bool {
    requested >= DEMAND_PRUNE_THRESHOLD
}

// Rule — A durable recovery needs a strictly newer fence and any explicitly expected fence must match.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures durable_recovery_fence_rule(retired, durable, expected, allowed)))]
pub fn durable_recovery_fence(retired: u64, durable: u64, expected: Option<u64>) -> bool {
    durable > retired && (expected.is_none() || expected == Some(durable))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetirementAction {
    Keep,
    RemoveStaged,
    RemovePublished,
    FenceRecorder,
    FenceReconnect,
}

// Rule — An exact published receipt wins over staging and only its current authority can fence and notify.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures retirement_action_rule(published, staged, current, source, action)))]
pub fn retirement_action(
    published: bool,
    staged: bool,
    current: bool,
    source: ConnectionEnd,
) -> RetirementAction {
    if published {
        if current {
            match source {
                ConnectionEnd::Recorder => RetirementAction::FenceRecorder,
                ConnectionEnd::ReconnectRequest => RetirementAction::FenceReconnect,
            }
        } else {
            RetirementAction::RemovePublished
        }
    } else if staged {
        RetirementAction::RemoveStaged
    } else {
        RetirementAction::Keep
    }
}

// Rule — A retained runtime placement must name the exact Agent and Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures runtime_placement_matches_rule(expected, observed, matched)))]
pub fn runtime_placement_matches(expected: (&str, &str), observed: Option<(&str, &str)>) -> bool {
    match observed {
        Some((agent, sandbox)) => agent == expected.0 && sandbox == expected.1,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StagingOwner {
    Local,
    Adopting,
    Same { task_finished: Option<bool> },
    Different { former_current: bool, same_token: bool },
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StagingAction {
    Insert,
    Reuse,
    Refuse,
}

// Rule — Reuse an admitted owner and its open task, or replace only when owner authority permits.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures staging_action_rule(reuse, owner, action)))]
pub fn staging_action(reuse: bool, owner: StagingOwner) -> StagingAction {
    match owner {
        StagingOwner::Local if reuse => StagingAction::Reuse,
        StagingOwner::Adopting => StagingAction::Insert,
        StagingOwner::Same { task_finished } if reuse && task_finished == Some(false) => {
            StagingAction::Reuse
        }
        StagingOwner::Same { .. } => StagingAction::Insert,
        StagingOwner::Different { former_current: false, same_token: false } => {
            StagingAction::Insert
        }
        _ => StagingAction::Refuse,
    }
}

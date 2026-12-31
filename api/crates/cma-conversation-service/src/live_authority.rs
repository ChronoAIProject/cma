//! Authority and staging for the live attachment registry.

use crate::live_recovery::LiveAgentAttachmentIdentity;
use crate::live_recovery_selection::{
    live_recovery_watermark, lost_recording, registry_authority_admitted, registry_replacement,
    registry_watermark_order, staging_action, RegistryReplacement, RegistryWatermarkOrder,
    StagingAction, StagingOwner,
};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LiveAgentRegistryError {
    #[error("a newer runtime generation is already attached")]
    StaleGeneration,
    #[error("the runtime generation is bound to another conversation")]
    ConversationMismatch,
    #[error("the live attachment is no longer registered")]
    NotAttached,
}

#[derive(Debug, Default)]
pub struct AuthorityWatermark {
    pub runtime_generation: u64,
    pub authority_fence: u64,
    pub fenced: bool,
    lost_conversation: Option<String>,
}

impl AuthorityWatermark {
    // formal: core — Match the exact lost conversation, generation and fence. | live_recovery_selection::lost_recording
    pub fn lost_recording_matches(&self, expected: (&str, u64, u64)) -> bool {
        lost_recording(
            expected,
            (
                self.lost_conversation.as_deref(),
                self.runtime_generation,
                self.authority_fence,
                self.fenced,
            ),
        )
    }

    // formal: core — Reset a watermark only for a newer generation and fence. | live_recovery_selection::registry_watermark_order
    pub fn accept(&mut self, generation: u64, fence: u64) {
        if registry_watermark_order(
            (generation, fence),
            (self.runtime_generation, self.authority_fence),
        ) == RegistryWatermarkOrder::Newer
        {
            *self = Self {
                runtime_generation: generation,
                authority_fence: fence,
                ..Self::default()
            };
        }
    }

    // formal: core — Accept an equal or newer control fence and clear any recorder mark. | live_recovery_selection::registry_watermark_order
    pub fn fence(&mut self, generation: u64, fence: u64) -> bool {
        if registry_watermark_order(
            (generation, fence),
            (self.runtime_generation, self.authority_fence),
        ) == RegistryWatermarkOrder::Older
        {
            return false;
        }
        self.runtime_generation = generation;
        self.authority_fence = fence;
        self.fenced = true;
        self.lost_conversation = None;
        true
    }

    // formal: core — Only the exact current unfenced authority records a lost conversation. | live_recovery_selection::live_recovery_watermark
    pub fn fence_lost_recording(&mut self, attachment: &LiveAgentAttachmentIdentity) {
        if live_recovery_watermark(
            attachment.runtime_generation,
            attachment.authority_fence,
            Some((self.runtime_generation, self.authority_fence, self.fenced)),
        ) {
            self.fenced = true;
            self.lost_conversation = Some(attachment.conversation_id.clone());
        }
    }
}

// formal: core — Reject a stale, zero or equal fenced authority. | live_recovery_selection::registry_authority_admitted
pub fn validate_authority(
    watermark: Option<&AuthorityWatermark>,
    generation: u64,
    fence: u64,
) -> Result<(), LiveAgentRegistryError> {
    let observed = watermark.map(|stored| {
        (
            stored.runtime_generation,
            stored.authority_fence,
            stored.fenced,
        )
    });
    if !registry_authority_admitted((generation, fence), observed) {
        return Err(LiveAgentRegistryError::StaleGeneration);
    }
    Ok(())
}

// formal: core — Retain the exact stale-generation and conflicting-conversation refusal. | live_recovery_selection::registry_replacement
pub fn validate_replacement(
    requested: (&str, u64, u64),
    retained: (&str, u64, u64),
) -> Result<(), LiveAgentRegistryError> {
    match registry_replacement(requested, retained) {
        RegistryReplacement::Stale => Err(LiveAgentRegistryError::StaleGeneration),
        RegistryReplacement::ConversationMismatch => {
            Err(LiveAgentRegistryError::ConversationMismatch)
        }
        RegistryReplacement::Allowed => Ok(()),
    }
}

/// Find a reusable entry or check permission to install a fresh staged writer.
// formal: core — Check each target before reading its owner. An exact reusable entry terminates the original ordered scan. | live_recovery_selection::staging_action
pub fn staged_candidate<'a, E: 'a>(
    expected: (&str, u64, u64),
    reuse: bool,
    entries: impl IntoIterator<Item = &'a E>,
    target: impl Fn(&'a E) -> (&'a str, u64, u64),
    owner: impl Fn(&E) -> StagingOwner,
) -> Result<Option<&'a E>, LiveAgentRegistryError> {
    let (_, generation, fence) = expected;
    for entry in entries {
        let retained = target(entry);
        validate_replacement(expected, retained)?;
        if registry_watermark_order((generation, fence), (retained.1, retained.2))
            != RegistryWatermarkOrder::Same
        {
            continue;
        }
        match staging_action(reuse, owner(entry)) {
            StagingAction::Reuse => return Ok(Some(entry)),
            StagingAction::Insert => {}
            StagingAction::Refuse => return Err(LiveAgentRegistryError::StaleGeneration),
        }
    }
    Ok(None)
}

/// Publish the verified receiver under its caller's lock before clearing recorder loss.
// formal: core — Only the exact recorder-loss receipt bypasses ordinary admission. Clear it after successful publication. | live_recovery_selection::lost_recording
pub fn publish_verified<S, T>(
    state: &mut S,
    expected: (&str, u64, u64),
    watermark: impl Fn(&mut S) -> Option<&mut AuthorityWatermark>,
    publish: impl FnOnce(&mut S) -> Result<T, LiveAgentRegistryError>,
) -> Result<T, LiveAgentRegistryError> {
    let recovering = watermark(state).is_some_and(|stored| stored.lost_recording_matches(expected));
    if !recovering {
        validate_authority(watermark(state).as_deref(), expected.1, expected.2)?;
    }
    let attachment = publish(state)?;
    if recovering {
        let stored = watermark(state).expect("recording loss is tracked");
        stored.fenced = false;
        stored.lost_conversation = None;
    }
    Ok(attachment)
}

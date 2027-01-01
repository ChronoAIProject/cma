use layer2_core::sandbox::{AgentOperationDelivery, AgentOperationKind};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("recording_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ContextReplayRefusal {
    pub stale_authority: bool,
    pub conflict: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AttachmentObservation<T> {
    ContextReplay(Result<T, ContextReplayRefusal>),
    Published(Option<(AgentOperationKind, AgentOperationDelivery)>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AttachmentRecording<T> {
    Continue(T),
    Conflict,
    OfferUnpublished,
    OfferPublished,
    SkipPending,
}

/// Route the original replay result or the verified attachment's final settings observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_recording_rule(observation, result)))]
pub fn attachment_recording<T>(observation: AttachmentObservation<T>) -> AttachmentRecording<T> {
    match observation {
        AttachmentObservation::ContextReplay(Ok(settled)) => AttachmentRecording::Continue(settled),
        AttachmentObservation::ContextReplay(Err(refusal)) => {
            if refusal.stale_authority || refusal.conflict {
                AttachmentRecording::Conflict
            } else {
                AttachmentRecording::OfferUnpublished
            }
        }
        AttachmentObservation::Published(Some((
            AgentOperationKind::UpdateSettings,
            AgentOperationDelivery::DispatchFenced | AgentOperationDelivery::RecoveryRequired,
        ))) => AttachmentRecording::SkipPending,
        AttachmentObservation::Published(_) => AttachmentRecording::OfferPublished,
    }
}

//! Provider observations used to replay a fenced image update.

use cma_sandbox_domain::lease::OpExecPhase;

use super::Confirmed;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("image_provider_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageProviderReplayLeg {
    Target,
    Anchor,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageProviderReplayRead<P> {
    Start(OpExecPhase),
    AnchorReservation { present: bool },
    AnchorPermit(Confirmed<Option<P>>),
    TargetPermit(Confirmed<Option<P>>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageProviderReplayStep<P> {
    ReadExecutingTarget,
    ReadAnchorReservation,
    ReadAnchorPermit,
    ReadRollbackTarget,
    Done(Option<(ImageProviderReplayLeg, P)>),
}

/// Rule — Replay a confirmed original launch. Read a rollback anchor before falling back to the target.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures image_provider_replay_result(read, step)))]
pub fn image_provider_replay<P>(read: ImageProviderReplayRead<P>) -> ImageProviderReplayStep<P> {
    use ImageProviderReplayRead as Read;
    use ImageProviderReplayStep as Step;

    match read {
        Read::Start(OpExecPhase::Executing) => Step::ReadExecutingTarget,
        Read::Start(OpExecPhase::FencingRollback) => Step::ReadAnchorReservation,
        Read::AnchorReservation { present: true } => Step::ReadAnchorPermit,
        Read::AnchorReservation { present: false } => Step::ReadRollbackTarget,
        Read::AnchorPermit(
            Confirmed::Applied(Some(permit)) | Confirmed::Replayed(Some(permit)),
        ) => Step::Done(Some((ImageProviderReplayLeg::Anchor, permit))),
        Read::AnchorPermit(_) => Step::ReadRollbackTarget,
        Read::TargetPermit(
            Confirmed::Applied(Some(permit)) | Confirmed::Replayed(Some(permit)),
        ) => Step::Done(Some((ImageProviderReplayLeg::Target, permit))),
        Read::TargetPermit(_) => Step::Done(None),
    }
}

/// Rule — Return the original permit only for the exact retained effect key.
#[cfg_attr(verus_keep_ghost, verus_spec(permit => ensures image_provider_replay_scope_result(replay, expected, permit)))]
pub fn image_provider_replay_scope<'a, P>(
    replay: Option<(&str, &'a P)>,
    expected: &str,
) -> Option<&'a P> {
    match replay {
        Some((effect, permit)) if effect == expected => Some(permit),
        _ => None,
    }
}

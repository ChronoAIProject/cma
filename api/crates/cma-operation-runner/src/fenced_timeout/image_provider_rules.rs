//! Provider observations used to replay a fenced image update.

use cma_sandbox_domain::{
    lease::OpExecPhase,
    runtime_binding::{same_runtime_binding, RuntimeBinding},
};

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

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageTakeoverSource {
    Refused,
    Original,
    ReadRecovery,
}

/// Rule — The original receiver is available only from the exact live admission binding.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    ensures image_takeover_original_result(live, original, admitted),
))]
pub fn image_takeover_original(live: Option<&RuntimeBinding>, original: &RuntimeBinding) -> bool {
    match live {
        Some(binding) => same_runtime_binding(binding, original),
        None => false,
    }
}

/// Rule — A live source needs the original binding and boot. A suspended source needs the original binding before recovery is consulted.
#[cfg_attr(verus_keep_ghost, verus_spec(source =>
    ensures image_takeover_source_result(live, suspended, original, source),
))]
pub fn image_takeover_source(
    live: Option<&RuntimeBinding>,
    suspended: Option<&RuntimeBinding>,
    original: &RuntimeBinding,
) -> ImageTakeoverSource {
    match live {
        Some(binding) => {
            if same_runtime_binding(binding, original)
                && matches!(&binding.boot_id, Some(boot) if !boot.as_str().is_empty())
            {
                ImageTakeoverSource::Original
            } else {
                ImageTakeoverSource::Refused
            }
        }
        None => match suspended {
            Some(binding) if same_runtime_binding(binding, original) => {
                ImageTakeoverSource::ReadRecovery
            }
            _ => ImageTakeoverSource::Refused,
        },
    }
}

/// Rule — Recovery of an unpublished source needs an observed quiescence record and successful validation.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    ensures image_takeover_recovery_result(observed, admitted),
))]
pub fn image_takeover_recovery<E>(observed: Option<Result<(), E>>) -> bool {
    matches!(observed, Some(Ok(())))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ImageTakeoverDispatch<'a> {
    pub handle: &'a str,
    pub sandbox: &'a str,
    pub home: &'a str,
    pub boot: &'a str,
    pub generation: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageTakeoverHome<'a> {
    Unread,
    Observed(Option<&'a str>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageTakeoverReceiver {
    Refused,
    ReadHome,
    Grant,
}

/// Rule — Check retained source, runtime handle and Sandbox first. Then require the exact Home, fresh boot and leg generation.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures image_takeover_receiver_result(source, original, sandbox, generation, dispatch, home, plan),
))]
pub fn image_takeover_receiver(
    source: bool,
    original: &RuntimeBinding,
    sandbox: &str,
    generation: Option<u64>,
    dispatch: &ImageTakeoverDispatch<'_>,
    home: ImageTakeoverHome<'_>,
) -> ImageTakeoverReceiver {
    use ImageTakeoverReceiver as Receiver;

    let Some(generation) = generation else {
        return Receiver::Refused;
    };
    if !source || original.runtime_id.as_str() != dispatch.handle || sandbox != dispatch.sandbox {
        return Receiver::Refused;
    }
    match home {
        ImageTakeoverHome::Unread => Receiver::ReadHome,
        ImageTakeoverHome::Observed(Some(home))
            if home == dispatch.home
                && !matches!(&original.boot_id, Some(boot) if boot.as_str() == dispatch.boot)
                && generation == dispatch.generation =>
        {
            Receiver::Grant
        }
        ImageTakeoverHome::Observed(_) => Receiver::Refused,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageTakeoverOriginalRead<P> {
    Anchor(Option<P>),
    Launch(Confirmed<Option<P>>),
}

/// Rule — An anchor blocks original takeover. A launch read must confirm the absence of the target permit by replay.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    ensures image_takeover_original_read_result(observed, admitted),
))]
pub fn image_takeover_original_read<P>(observed: ImageTakeoverOriginalRead<P>) -> bool {
    matches!(
        observed,
        ImageTakeoverOriginalRead::Anchor(None)
            | ImageTakeoverOriginalRead::Launch(Confirmed::Replayed(None))
    )
}

/// Rule — Only a matching retained anchor supplies the original deadline for the active-deadline check.
#[cfg_attr(verus_keep_ghost, verus_spec(deadline =>
    ensures image_takeover_anchor_result(generation, anchor, deadline),
))]
pub fn image_takeover_anchor<D>(generation: u64, anchor: Option<(u64, D)>) -> Option<D> {
    match anchor {
        Some((recorded, deadline)) if generation == recorded => Some(deadline),
        _ => None,
    }
}

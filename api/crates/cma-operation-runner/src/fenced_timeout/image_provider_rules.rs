//! Provider observations used to replay a fenced image update.

use cma_sandbox_domain::{
    lease::{ActiveOpLease, OpExecPhase},
    runtime_binding::{same_runtime_binding, RuntimeBinding},
};

use super::{
    image_update_rules::{exact_permit, image_boot_ready, PermitPin},
    Confirmed, OperationContext,
};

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

/// Rule — Boot needs the original Home identity and pinned predecessor, then selects the launch leg.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures image_boot_admission_result(home, predecessor, phase, plan),
))]
pub fn image_boot_admission<H, P, E>(
    home: Option<Result<H, E>>,
    predecessor: Option<P>,
    phase: OpExecPhase,
) -> Option<(H, P, ImageProviderReplayLeg)> {
    let (Some(Ok(home)), Some(predecessor)) = (home, predecessor) else {
        return None;
    };
    let leg = match phase {
        OpExecPhase::Executing => ImageProviderReplayLeg::Target,
        OpExecPhase::FencingRollback => ImageProviderReplayLeg::Anchor,
    };
    Some((home, predecessor, leg))
}

/// Rule — An observed replay must match the full retained permit; absent replay leaves the retained launch unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures image_launch_permit_result(held, replay, allowed),
))]
pub fn image_launch_permit(held: Option<PermitPin<'_>>, replay: Option<PermitPin<'_>>) -> bool {
    match (held, replay) {
        (_, None) => true,
        (Some(held), Some(replay)) => exact_permit(held, replay),
        (None, Some(_)) => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageBootObservation<'a, E> {
    Handle {
        requested: &'a str,
        returned: &'a str,
    },
    Status {
        validation: Result<(), E>,
        installation_ready: bool,
        restore_pending: bool,
        previous_boot: Option<&'a str>,
        observed_boot: &'a str,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageBootStep<E> {
    ReadStatus,
    BindReceiver,
    Refused,
    InvalidStatus(E),
}

/// Rule — Read status only for the original handle. Preserve validation failures before readiness and fresh-boot checks.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures image_boot_observation_result(read, step),
))]
pub fn image_boot_observation<E>(read: ImageBootObservation<'_, E>) -> ImageBootStep<E> {
    use ImageBootStep as Step;
    match read {
        ImageBootObservation::Handle {
            requested,
            returned,
        } => {
            if requested == returned {
                Step::ReadStatus
            } else {
                Step::Refused
            }
        }
        ImageBootObservation::Status {
            validation: Err(error),
            ..
        } => Step::InvalidStatus(error),
        ImageBootObservation::Status {
            validation: Ok(()),
            installation_ready,
            restore_pending,
            previous_boot,
            observed_boot,
        } => {
            if image_boot_ready(
                installation_ready,
                restore_pending,
                previous_boot,
                observed_boot,
            ) {
                Step::BindReceiver
            } else {
                Step::Refused
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageStoppedRead<P> {
    Admission {
        phase: OpExecPhase,
        rollback_generation: Option<u64>,
        target_generation: u64,
    },
    Source {
        observed: Option<P>,
        rollback: bool,
    },
    Parked(Option<P>),
    Retained {
        observed: P,
        admission_matches: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageStoppedStep<P> {
    ReadOriginal,
    ReadTarget,
    ReadParked,
    ReadAdmission(P),
    Done(Option<P>),
}

/// Rule — Read only an unlaunched original or rollback source, then its parked fallback if needed. Return the original observation only after the admission reread.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures image_stopped_read_result(read, step),
))]
pub fn image_stopped_read<P>(read: ImageStoppedRead<P>) -> ImageStoppedStep<P> {
    use ImageStoppedRead as Read;
    use ImageStoppedStep as Step;
    match read {
        Read::Admission {
            phase: OpExecPhase::Executing,
            rollback_generation: Some(_),
            ..
        } => Step::Done(None),
        Read::Admission {
            rollback_generation: Some(generation),
            target_generation,
            ..
        } if generation == target_generation => Step::ReadTarget,
        Read::Admission { .. } => Step::ReadOriginal,
        Read::Source {
            observed: Some(provider),
            ..
        }
        | Read::Parked(Some(provider)) => Step::ReadAdmission(provider),
        Read::Source {
            observed: None,
            rollback: true,
        } => Step::ReadParked,
        Read::Source {
            observed: None,
            rollback: false,
        }
        | Read::Parked(None) => Step::Done(None),
        Read::Retained {
            observed,
            admission_matches: true,
        } => Step::Done(Some(observed)),
        Read::Retained {
            admission_matches: false,
            ..
        } => Step::Done(None),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ImageStoppedIdentity<'a> {
    pub uid: &'a str,
    pub home: &'a str,
    pub generation: u64,
    pub image: &'a str,
    pub version: &'a str,
}

/// Rule — A stopped observation belongs to the exact native authority, Home, requested generation and image, with a recorded resource version.
#[cfg_attr(verus_keep_ghost, verus_spec(qualified =>
    ensures image_stopped_identity_result(uid, home, generation, image, observed, qualified),
))]
pub fn image_stopped_identity(
    uid: Option<&str>,
    home: Option<&str>,
    generation: u64,
    image: Option<&str>,
    observed: &ImageStoppedIdentity<'_>,
) -> bool {
    matches!(uid, Some(uid) if uid == observed.uid)
        && matches!(home, Some(home) if home == observed.home)
        && generation == observed.generation
        && matches!(image, Some(image) if image == observed.image)
        && !observed.version.is_empty()
}

/// Rule — A physically stopped anchor keeps its binding. A different or unread source still needs the provider stop.
#[cfg_attr(verus_keep_ghost, verus_spec(stopped =>
    ensures image_physical_stop_result(observed, stopped),
))]
pub fn image_physical_stop<E>(observed: Result<(), E>) -> bool {
    observed.is_ok()
}

/// Rule — The exact closed target finality must belong to the allocation, operation, originating fence and admitted generation.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures image_rollback_authority_result(allocation, operation, origin, generation,
        final_operation, final_origin, final_generation, allowed),
))]
pub fn image_rollback_authority(
    allocation: bool,
    operation: &str,
    origin: u64,
    generation: u64,
    final_operation: &str,
    final_origin: u64,
    final_generation: u64,
) -> bool {
    allocation
        && operation == final_operation
        && origin == final_origin
        && generation == final_generation
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageReopenAttempt {
    Revive,
    Target(i64),
    Rollback(i64),
}

/// Rule — Preserve the current credential only when no replacement is pending and the original image leg has an admitted deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(ready =>
    ensures image_reopen_authority_result(current, pending, attempt, ready),
))]
pub fn image_reopen_authority<C, P>(
    current: Option<C>,
    pending: Option<P>,
    attempt: ImageReopenAttempt,
) -> Option<(C, i64)> {
    let (Some(current), None) = (current, pending) else {
        return None;
    };
    match attempt {
        ImageReopenAttempt::Target(deadline) | ImageReopenAttempt::Rollback(deadline) => {
            Some((current, deadline))
        }
        ImageReopenAttempt::Revive => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ImageCredentialSource<'a> {
    Managed,
    ManagedConnection {
        service: &'a str,
        connection: &'a str,
        repository: &'a str,
        private_read: bool,
    },
    Provided {
        digest: &'a str,
    },
    Binding {
        id: &'a str,
        endpoint: Option<&'a str>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ImageCredentialAuthority<'a> {
    pub generation: u64,
    pub provider_key_id: &'a str,
    pub provider_state_version: i64,
    pub issued_at: &'a str,
    pub expires_at: &'a str,
    pub grant_fingerprint: &'a str,
}

/// Rule — Compare every coordinate of the same credential source variant.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures image_credential_source_matches_result(left, right, same)))]
pub fn image_credential_source_matches(
    left: ImageCredentialSource<'_>,
    right: ImageCredentialSource<'_>,
) -> bool {
    match (left, right) {
        (ImageCredentialSource::Managed, ImageCredentialSource::Managed) => true,
        (
            ImageCredentialSource::ManagedConnection {
                service: a,
                connection: b,
                repository: c,
                private_read: d,
            },
            ImageCredentialSource::ManagedConnection {
                service: x,
                connection: y,
                repository: z,
                private_read: w,
            },
        ) => a == x && b == y && c == z && d == w,
        (
            ImageCredentialSource::Provided { digest: a },
            ImageCredentialSource::Provided { digest: b },
        ) => a == b,
        (
            ImageCredentialSource::Binding {
                id: a,
                endpoint: left,
            },
            ImageCredentialSource::Binding {
                id: b,
                endpoint: right,
            },
        ) => {
            a == b
                && match (left, right) {
                    (Some(left), Some(right)) => left == right,
                    (None, None) => true,
                    _ => false,
                }
        }
        _ => false,
    }
}

/// Rule — Compare authority presence and all six coordinates when both authorities are present.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures image_optional_credential_authority_matches_result(left, right, same)))]
pub fn image_optional_credential_authority_matches(
    left: Option<ImageCredentialAuthority<'_>>,
    right: Option<ImageCredentialAuthority<'_>>,
) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => {
            left.generation == right.generation
                && left.provider_key_id == right.provider_key_id
                && left.provider_state_version == right.provider_state_version
                && left.issued_at == right.issued_at
                && left.expires_at == right.expires_at
                && left.grant_fingerprint == right.grant_fingerprint
        }
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageReopenMaterialRead<'a> {
    Identity {
        sandbox: (&'a str, &'a str),
        owner: (&'a str, &'a str),
        source: (ImageCredentialSource<'a>, ImageCredentialSource<'a>),
        authority: (ImageCredentialAuthority<'a>, ImageCredentialAuthority<'a>),
    },
    Source(bool),
    Connection(bool),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageReopenMaterialStep {
    CheckSource,
    CheckConnection,
    Done(bool),
}

/// Rule — Require the exact credential coordinates, then the observed source and connection in order.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures image_reopen_material_result(read, step),
))]
pub fn image_reopen_material(read: ImageReopenMaterialRead<'_>) -> ImageReopenMaterialStep {
    use ImageReopenMaterialRead as Read;
    use ImageReopenMaterialStep as Step;
    match read {
        Read::Identity {
            sandbox,
            owner,
            source,
            authority,
        } => {
            let (current, expected) = authority;
            if sandbox.0 != sandbox.1 || owner.0 != owner.1 {
                return Step::Done(false);
            }
            if image_credential_source_matches(source.0, source.1)
                && image_optional_credential_authority_matches(Some(current), Some(expected))
            {
                Step::CheckSource
            } else {
                Step::Done(false)
            }
        }
        Read::Source(false) => Step::Done(false),
        Read::Source(true) => Step::CheckConnection,
        Read::Connection(valid) => Step::Done(valid),
    }
}

/// Rule — Reopen only with an exact renewal of the participants' lease and strict time remaining.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures image_reopen_lease_result(renewed, participants, now, allowed),
))]
pub fn image_reopen_lease(
    renewed: Option<&ActiveOpLease>,
    participants: &ActiveOpLease,
    now: i64,
) -> bool {
    matches!(renewed, Some(lease) if lease.renews(participants) && now < lease.observe().until_ms)
}

/// Rule — Only an applied or replayed dispatch may proceed to retained Stop and then reopen.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures image_reopen_dispatch_result(dispatch, allowed),
))]
pub fn image_reopen_dispatch(dispatch: Confirmed<()>) -> bool {
    matches!(dispatch, Confirmed::Applied(()) | Confirmed::Replayed(()))
}

/// Rule — A normalized receipt context must retain the complete numbered claim, resource and quiescence target.
#[cfg_attr(verus_keep_ghost, verus_spec(matched =>
    ensures image_reopen_context_result(expected, receipt, matched),
))]
pub fn image_reopen_context(expected: &OperationContext, receipt: &OperationContext) -> bool {
    expected.renews_receiver_operation(receipt) && receipt.renews_receiver_operation(expected)
}

//! Decide how a numbered image update ends.

#[cfg(verus_keep_ghost)]
use super::image_update_recovery_rules::one_comparison;
use crate::rules::lower_hex_64;
#[cfg(verus_keep_ghost)]
use crate::rules::lower_hex_rule;
use cma_operation_runner::fenced_timeout::RollbackCause;
use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_domain::OpExecPhase;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("image_update_terminal_rules_spec.rs");

/// What one Sandbox row keeps or counts when an update ends.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct EndRow<'a, H> {
    pub id: &'a str,
    pub owner: &'a str,
    pub home: &'a H,
    pub revision: u64,
}

/// Rule — An end has an exact receipt digest. It publishes the next revision of the same Sandbox, with the same owner and the same Home.
#[cfg_attr(verus_keep_ghost, verus_spec(follows =>
    requires lower_hex_rule(receipt@, true) && next.id@ == current.id@ && next.owner@ == current.owner@
        ==> same_home.requires((next.home, current.home)) && one_comparison(same_home, next.home, current.home),
    ensures update_end_follows_rule(receipt@, current, next, same_home, follows)
))]
pub fn update_end_follows<H>(
    receipt: &[u8],
    current: &EndRow<'_, H>,
    next: &EndRow<'_, H>,
    same_home: impl FnOnce(&H, &H) -> bool,
) -> bool {
    if !lower_hex_64(receipt)
        || next.id != current.id
        || next.owner != current.owner
        || !same_home(next.home, current.home)
    {
        return false;
    }
    match current.revision.checked_add(1) {
        Some(revision) => next.revision == revision,
        None => false,
    }
}

/// How an image update ends, with the authority of a rollback.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum UpdateEnd<R> {
    Target,
    Original(R),
    Paused(R),
}

/// Rule — A finished update ends Active on its target. A rolled back one ends Active or Paused on the original. No other status ends an update.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures update_end_rule(rollback, status, end)))]
pub fn update_end<R>(rollback: Option<R>, status: SandboxStatus) -> Option<UpdateEnd<R>> {
    match (rollback, status) {
        (None, SandboxStatus::Active) => Some(UpdateEnd::Target),
        (Some(authority), SandboxStatus::Active) => Some(UpdateEnd::Original(authority)),
        (Some(authority), SandboxStatus::Paused) => Some(UpdateEnd::Paused(authority)),
        _ => None,
    }
}

/// Rule — A leg ends only with the batch that its row stores.
#[cfg_attr(verus_keep_ghost, verus_spec(dispatch =>
    requires (stored, used) matches (Some(stored), Some(used))
        ==> same.requires((&stored, used)) && one_comparison(same, &stored, used),
    ensures used_dispatch_rule(stored, used, same, dispatch)
))]
pub fn used_dispatch<D>(
    stored: Option<D>,
    used: Option<&D>,
    same: impl FnOnce(&D, &D) -> bool,
) -> Option<D> {
    match (stored, used) {
        (Some(stored), Some(used)) => {
            if same(&stored, used) {
                Some(stored)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// The runtime that the published row names as running.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct EndedRuntime<'a> {
    pub id: &'a str,
    pub image: &'a str,
    pub generation: Option<u64>,
    pub boot: Option<&'a str>,
}

/// The receiver that took the batch of this leg.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct UsedReceiver<'a> {
    pub runtime_id: &'a str,
    pub generation: u64,
    pub boot_id: &'a str,
}

/// Rule — An Active Sandbox runs the image and the generation of its leg, in the runtime and the boot that took the batch.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures active_runtime_rule(runtime, image, generation, receiver, admitted)))]
pub fn active_runtime_admitted(
    runtime: Option<EndedRuntime<'_>>,
    image: &str,
    generation: u64,
    receiver: &UsedReceiver<'_>,
) -> bool {
    let Some(runtime) = runtime else {
        return false;
    };
    let counted = match runtime.generation {
        Some(held) => held == generation,
        None => false,
    };
    let booted = match runtime.boot {
        Some(boot) => boot == receiver.boot_id,
        None => false,
    };
    runtime.image == image
        && runtime.id == receiver.runtime_id
        && counted
        && receiver.generation == generation
        && booted
}

/// One retained runtime and its image.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedImage<'a> {
    pub id: &'a str,
    pub image: &'a str,
}

/// Rule — A Paused Sandbox sent no batch, runs nothing and keeps the original runtime with its image.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures paused_runtime_rule(dispatch, runtime, retained, original, admitted)))]
pub fn paused_runtime_admitted<D, R>(
    dispatch: Option<D>,
    runtime: Option<R>,
    retained: Option<RetainedImage<'_>>,
    original: &RetainedImage<'_>,
) -> bool {
    let kept = match retained {
        Some(retained) => retained.image == original.image && retained.id == original.id,
        None => false,
    };
    dispatch.is_none() && runtime.is_none() && kept
}

/// Rule — The ended row counts up to the generation of its leg and leaves no update behind.
#[cfg_attr(verus_keep_ghost, verus_spec(settled => ensures end_generation_rule(high_water, generation, followup, settled)))]
pub fn end_generation_settled<F>(high_water: u64, generation: u64, followup: Option<F>) -> bool {
    high_water == generation && followup.is_none()
}

/// The recorded request of an image update and its times.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct EndedRequest<'a, T> {
    pub target: &'a str,
    pub started: Option<T>,
    pub completed: Option<T>,
    pub failed: Option<T>,
}

/// Rule — A rollback fails only the request of its own target that was started and has no end yet.
#[cfg_attr(verus_keep_ghost, verus_spec(fails => ensures request_fails_rule(target, request, fails)))]
pub fn request_fails<T>(target: &str, request: Option<EndedRequest<'_, T>>) -> bool {
    match request {
        Some(request) => {
            request.target == target
                && request.started.is_some()
                && request.completed.is_none()
                && request.failed.is_none()
        }
        None => false,
    }
}

/// What the owner of the Sandbox reads about a failed update.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateFailure {
    Refused,
    TimedOut,
}

/// Rule — Only a passed deadline reads as a timeout. Every other cause reads as a refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(failure => ensures update_failure_rule(cause, failure)))]
pub fn update_failure(cause: RollbackCause) -> UpdateFailure {
    match cause {
        RollbackCause::EffectRefused | RollbackCause::CreateCredentialExpiry => {
            UpdateFailure::Refused
        }
        RollbackCause::Deadline => UpdateFailure::TimedOut,
    }
}

/// Rule — The first recorded failure stays. Without one the rollback names its own.
#[cfg_attr(verus_keep_ghost, verus_spec(failure => ensures first_failure_rule(recorded, named, failure)))]
pub fn first_failure<F>(recorded: Option<F>, named: F) -> F {
    match recorded {
        Some(failure) => failure,
        None => named,
    }
}

/// Rule — A change records the observed time, or the stored one when it comes later. The first different byte of the two texts decides, and a text that only goes on is the later one.
#[cfg_attr(verus_keep_ghost, verus_spec(later => ensures later_time_rule(observed, stored, later)))]
pub fn later_time<'a>(observed: &'a str, stored: &'a str) -> &'a str {
    let (now, kept) = (observed.as_bytes(), stored.as_bytes());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant now@ == observed.spec_bytes(), kept@ == stored.spec_bytes(),
            index <= now.len(), index <= kept.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] now@[i] == kept@[i],
        decreases now.len() - index
    ))]
    while index < now.len() && index < kept.len() {
        if now[index] < kept[index] {
            return stored;
        }
        if now[index] > kept[index] {
            return observed;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    proof! {
        if now@.len() < kept@.len() {
            // The first byte that only the stored text has.
            assert(0 <= kept@[now@.len() as int]);
            assert(text_precedes(now@, kept@));
        }
    }
    if now.len() < kept.len() {
        stored
    } else {
        observed
    }
}

/// The new image of a finished update has no name.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct UnnamedImage;

/// Rule — Only a finished update that leaves Rotating for Active reports its new image. That image needs a name.
#[cfg_attr(verus_keep_ghost, verus_spec(image => ensures reported_image_rule(from, to, running, rolled_back, image)))]
pub fn reported_image<'a>(
    from: SandboxStatus,
    to: SandboxStatus,
    running: Option<&'a str>,
    rolled_back: bool,
) -> Result<Option<&'a str>, UnnamedImage> {
    match (rolled_back, from, to) {
        (false, SandboxStatus::Rotating, SandboxStatus::Active) => match running {
            Some(image) => {
                if image.is_empty() {
                    Err(UnnamedImage)
                } else {
                    Ok(Some(image))
                }
            }
            None => Err(UnnamedImage),
        },
        _ => Ok(None),
    }
}

/// Rule — A rolled back update ends in its rollback, a finished one in its execution.
#[cfg_attr(verus_keep_ghost, verus_spec(phase => ensures ended_phase_rule(rolled_back, phase)))]
pub fn ended_phase(rolled_back: bool) -> OpExecPhase {
    if rolled_back {
        OpExecPhase::FencingRollback
    } else {
        OpExecPhase::Executing
    }
}

/// Rule — The receipt names the interrupted Pause only when the update reopened the Sandbox and has one to resume.
#[cfg_attr(verus_keep_ghost, verus_spec(resumed => ensures resumed_pause_rule(dispatch, pause, resumed)))]
pub fn resumed_pause<D, P>(dispatch: Option<D>, pause: Option<P>) -> Option<(D, P)> {
    match (dispatch, pause) {
        (Some(dispatch), Some(pause)) => Some((dispatch, pause)),
        _ => None,
    }
}

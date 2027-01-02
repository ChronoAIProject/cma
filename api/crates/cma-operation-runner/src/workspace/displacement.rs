//! Choose the disposition of a CreateWorkspace pinned to a Runtime.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("displacement_spec.rs");

/// Identity shared by the stored pin, the parent binding and the verified predecessor.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkspaceRuntimePin<'a> {
    pub sandbox_id: &'a str,
    pub runtime_id: &'a str,
    pub generation: u64,
    pub boot_id: &'a str,
    pub home_identity: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceDisplacement {
    Continue,
    WaitForStop,
    SettleInterrupted,
}

/// Comparison of the provider observation with the parent read under the publication lock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorkspaceObservedParent {
    pub revision: u64,
    pub same_runtime: bool,
    pub same_home: bool,
    pub same_status: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceStopSource {
    Recorded,
    Observed,
    Refuse,
}

// Rule — Settlement prefers the recorded stop, and a supplied fresh observation must still name the locked parent.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures workspace_stop_source_rule(locked_revision, has_recorded_stop, observation, source)))]
pub fn workspace_stop_source(
    locked_revision: u64,
    has_recorded_stop: bool,
    observation: Option<WorkspaceObservedParent>,
) -> WorkspaceStopSource {
    if let Some(parent) = observation {
        if parent.revision != locked_revision
            || !parent.same_runtime
            || !parent.same_home
            || !parent.same_status
        {
            return WorkspaceStopSource::Refuse;
        }
    }
    if has_recorded_stop {
        WorkspaceStopSource::Recorded
    } else if observation.is_some() {
        WorkspaceStopSource::Observed
    } else {
        WorkspaceStopSource::Refuse
    }
}

/// Rule — Continue on the original Runtime or before the first pin. Settle a displaced pin only with exact stop evidence. Otherwise wait.
///
/// `stopped` comes from a qualified physical observation for the Sandbox. A missing
/// parent binding leaves `current` empty. The caller still fences the Workspace and
/// its exact operation in the terminal transaction.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_displacement_rule(pinned, current, stopped, result)))]
pub fn workspace_displacement(
    pinned: Option<WorkspaceRuntimePin<'_>>,
    current: Option<WorkspaceRuntimePin<'_>>,
    stopped: Option<WorkspaceRuntimePin<'_>>,
) -> WorkspaceDisplacement {
    let Some(pinned) = pinned else {
        return WorkspaceDisplacement::Continue;
    };
    if let Some(current) = current {
        if pinned.sandbox_id == current.sandbox_id
            && pinned.runtime_id == current.runtime_id
            && pinned.generation == current.generation
            && pinned.boot_id == current.boot_id
            && pinned.home_identity == current.home_identity
        {
            return WorkspaceDisplacement::Continue;
        }
    }
    if let Some(stopped) = stopped {
        if pinned.sandbox_id == stopped.sandbox_id
            && pinned.runtime_id == stopped.runtime_id
            && pinned.generation == stopped.generation
            && pinned.boot_id == stopped.boot_id
            && pinned.home_identity == stopped.home_identity
        {
            return WorkspaceDisplacement::SettleInterrupted;
        }
    }
    WorkspaceDisplacement::WaitForStop
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceResumeStop {
    Admit,
    ObservePins,
    WaitForStop,
}

/// Rule — A forward Runtime-loss Resume without newly qualified stop evidence checks every pinned initialization before deciding.
/// `pinned` is absent until the caller reads the Workspace rows in its transaction.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_resume_stop_rule(forward, resume, runtime_loss, evidence, pinned, result)))]
pub fn resume_workspace_stop(
    forward: bool,
    resume: bool,
    runtime_loss: bool,
    evidence: bool,
    pinned: Option<bool>,
) -> WorkspaceResumeStop {
    if !forward || !resume || !runtime_loss || evidence {
        return WorkspaceResumeStop::Admit;
    }
    match pinned {
        None => WorkspaceResumeStop::ObservePins,
        Some(true) => WorkspaceResumeStop::WaitForStop,
        Some(false) => WorkspaceResumeStop::Admit,
    }
}

// Rule — A lost settlement reply is confirmed only by the exact receipt and failed aggregate.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures interruption_readback_rule(receipt, aggregate, confirmed)))]
pub fn interruption_readback(receipt: bool, aggregate: bool) -> bool {
    receipt && aggregate
}

/// Identity carried by a Workspace claim and its recorded stop.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorkspaceStopClaim<'a> {
    pub workspace: &'a str,
    pub owner: &'a str,
    pub originating_fence: u64,
}

// Rule — A recorded stop must belong to the exact Workspace, owner, originating fence and Runtime target.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures workspace_stop_claim_rule(expected, observed, exact_target, accepted)))]
pub fn workspace_stop_claim_matches(
    expected: Option<WorkspaceStopClaim<'_>>,
    observed: WorkspaceStopClaim<'_>,
    exact_target: bool,
) -> bool {
    let Some(expected) = expected else {
        return false;
    };
    exact_target
        && expected.workspace == observed.workspace
        && expected.owner == observed.owner
        && expected.originating_fence == observed.originating_fence
}

// Rule — A saved Pause requires the exact claim and both outer and physical Runtime identities.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures workspace_recorded_pause_rule(expected, recorded, exact_target, pinned, outer, physical, accepted)))]
pub fn workspace_recorded_pause(
    expected: Option<WorkspaceStopClaim<'_>>,
    recorded: WorkspaceStopClaim<'_>,
    exact_target: bool,
    pinned: WorkspaceRuntimePin<'_>,
    outer: WorkspaceRuntimePin<'_>,
    physical: Option<WorkspaceRuntimePin<'_>>,
) -> bool {
    workspace_stop_claim_matches(expected, recorded, exact_target)
        && workspace_pause_stop(pinned, outer)
        && match physical {
            Some(physical) => workspace_pause_stop(pinned, physical),
            None => false,
        }
}

// Rule — A recorded Pause must name the complete pinned Runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures workspace_pause_stop_rule(pinned, paused, accepted)))]
pub fn workspace_pause_stop(
    pinned: WorkspaceRuntimePin<'_>,
    paused: WorkspaceRuntimePin<'_>,
) -> bool {
    pinned.sandbox_id == paused.sandbox_id
        && pinned.runtime_id == paused.runtime_id
        && pinned.generation == paused.generation
        && pinned.boot_id == paused.boot_id
        && pinned.home_identity == paused.home_identity
}

/// Identity of the immutable Workspace pin and its provider capture.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorkspaceCapturedPod<'a> {
    pub operation: &'a str,
    pub runtime: WorkspaceRuntimePin<'a>,
    pub member_uid: &'a str,
    pub pod_uid: &'a str,
    pub request_digest: &'a str,
}

// Rule — A captured Pod belongs to the original Workspace operation and Runtime on the exact retained member.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures workspace_capture_rule(operation, pin, expected_member, capture, accepted)))]
pub fn workspace_capture_matches(
    operation: &str,
    pin: WorkspaceRuntimePin<'_>,
    expected_member: &str,
    capture: WorkspaceCapturedPod<'_>,
) -> bool {
    operation == capture.operation
        && workspace_pause_stop(pin, capture.runtime)
        && !capture.member_uid.is_empty()
        && expected_member == capture.member_uid
        && !capture.pod_uid.is_empty()
        && !capture.request_digest.is_empty()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeWorkspacePin {
    SaveCapture,
    ReuseCapture,
    WaitForCapture,
    Refuse,
}

// Rule — A native initialization may pin or retry only with a capture of its exact original Runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_workspace_pin_rule(target, stored, fresh, result)))]
pub fn native_workspace_pin(
    target: Option<bool>,
    stored: Option<bool>,
    fresh: Option<bool>,
) -> NativeWorkspacePin {
    match (target, stored, fresh) {
        (None | Some(true), None, Some(true)) => NativeWorkspacePin::SaveCapture,
        (Some(true), Some(true), None | Some(true)) => NativeWorkspacePin::ReuseCapture,
        (_, None, None) => NativeWorkspacePin::WaitForCapture,
        _ => NativeWorkspacePin::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorkspacePredecessorIdentity<'a> {
    pub member_uid: &'a str,
    pub generation: u64,
    pub home_identity: &'a str,
    pub request_sha256: &'a str,
}

// Rule — A runtime-loss Resume uses the stopped revision of the exact captured predecessor on the retained member.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures workspace_runtime_loss_predecessor_rule(stopped, captured, retained_member, stopped_version, permit_version, accepted)))]
pub fn workspace_runtime_loss_predecessor(
    stopped: WorkspacePredecessorIdentity<'_>,
    captured: WorkspacePredecessorIdentity<'_>,
    retained_member: &str,
    stopped_version: &str,
    permit_version: &str,
) -> bool {
    !stopped.member_uid.is_empty()
        && stopped.member_uid == retained_member
        && stopped.member_uid == captured.member_uid
        && stopped.generation == captured.generation
        && stopped.home_identity == captured.home_identity
        && !stopped.request_sha256.is_empty()
        && stopped.request_sha256 == captured.request_sha256
        && !stopped_version.is_empty()
        && stopped_version == permit_version
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorkspaceReplacementObservation<'a> {
    pub member_uid: &'a str,
    pub provider_version: &'a str,
    pub pod_uid: &'a str,
    pub generation: u64,
    pub boot_id: &'a str,
    pub home_identity: &'a str,
}

// Rule — A replacement must name the current successor Pod, distinct from the captured Pod on the same retained member and Home.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures workspace_replacement_stop_rule(pinned, current, member_uid, predecessor, observed, accepted)))]
pub fn workspace_replacement_stop(
    pinned: WorkspaceRuntimePin<'_>,
    current: WorkspaceRuntimePin<'_>,
    member_uid: &str,
    predecessor: (&str, &str),
    observed: WorkspaceReplacementObservation<'_>,
) -> bool {
    pinned.sandbox_id == current.sandbox_id
        && pinned.runtime_id == current.runtime_id
        && pinned.home_identity == current.home_identity
        && pinned.generation > 0
        && current.generation > pinned.generation
        && !pinned.boot_id.is_empty()
        && !current.boot_id.is_empty()
        && current.boot_id != pinned.boot_id
        && !member_uid.is_empty()
        && predecessor.0 == member_uid
        && observed.member_uid == member_uid
        && !predecessor.1.is_empty()
        && predecessor.1 != observed.pod_uid
        && !observed.provider_version.is_empty()
        && !observed.pod_uid.is_empty()
        && observed.generation == current.generation
        && observed.boot_id == current.boot_id
        && observed.home_identity == current.home_identity
}

/// The qualified facts about one Workspace pinned to the retained Runtime.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorkspacePinnedStop {
    pub recorded_pause: bool,
    pub recorded_runtime_loss: bool,
}

// Rule — A forward Resume may pass the complete set of pinned Workspaces only if every row has a qualified stop.
#[cfg_attr(verus_keep_ghost, verus_spec(covered => ensures workspace_pinned_stops_rule(pins, covered)))]
pub fn workspace_pinned_stops(pins: &[WorkspacePinnedStop]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= pins@.len(),
        forall|i: int| 0 <= i < index ==> #[trigger] pinned_stop_covered(pins@[i]),
        decreases pins.len() - index,
    ))]
    while index < pins.len() {
        let stop = pins[index];
        if !stop.recorded_pause && !stop.recorded_runtime_loss {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!pinned_stop_covered(pins@[index as int]));
            }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(pinned_stop_covered(pins@[index as int]));
        }
        index += 1;
    }
    true
}

/// One Workspace's qualified capture on the already matched Runtime pin.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorkspacePinnedCapture<'a> {
    pub recorded_pause: bool,
    /// Member UID, Pod UID and request digest, in that order.
    pub capture: Option<(&'a str, &'a str, &'a str)>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspacePredecessorCapture {
    Absent,
    Use(usize),
    Unconfirmed(usize),
    Conflict,
}

// Rule — Every unresolved Workspace must identify the same captured predecessor Pod, in scan order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_pinned_capture_rule(pins, result)))]
pub fn workspace_pinned_capture(
    pins: &[WorkspacePinnedCapture<'_>],
) -> WorkspacePredecessorCapture {
    use WorkspacePredecessorCapture::{Absent, Conflict, Unconfirmed, Use};

    let mut result = Absent;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= pins@.len(),
        result == predecessor_capture_prefix(pins@, index as nat),
        result matches Use(first) ==> first < index,
        decreases pins.len() - index,
    ))]
    while index < pins.len() {
        let pin = pins[index];
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! {
            let ghost previous = result;
        }
        if !pin.recorded_pause {
            result = match (result, pin.capture) {
                (Absent | Use(_), None) => Unconfirmed(index),
                (Absent, Some(_)) => Use(index),
                (Use(first), Some((member, pod, digest))) => match pins[first].capture {
                    Some((original_member, original_pod, original_digest))
                        if original_member == member
                            && original_pod == pod
                            && original_digest == digest =>
                    {
                        Use(first)
                    }
                    _ => Conflict,
                },
                (Unconfirmed(_) | Conflict, _) => result,
            };
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(pins@[index as int] == pin);
            reveal_with_fuel(predecessor_capture_prefix, 2);
            assert(result == predecessor_capture_step(pins@, index, previous));
            assert(result == predecessor_capture_prefix(pins@, index as nat + 1));
        }
        index += 1;
    }
    result
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceTransitionPath {
    Replay,
    ReadStopped,
    Prepare,
    Refuse,
    ObserveStop,
    Reserve,
    ReserveWithStop,
}

// Rule — Replay uses the stored permit. A fresh Resume uses the exact stopped provider and attaches qualified Workspace stop evidence when available.
#[cfg_attr(verus_keep_ghost, verus_spec(path => ensures workspace_transition_path_rule(replay, resume, stopped, proposal, runtime_loss, observed_stop, path)))]
pub fn workspace_transition_path(
    replay: bool,
    resume: bool,
    stopped: Option<(&str, &str)>,
    proposal: Option<(&str, &str)>,
    runtime_loss: bool,
    observed_stop: Option<bool>,
) -> WorkspaceTransitionPath {
    use WorkspaceTransitionPath::{ObserveStop, Prepare, ReadStopped, Refuse, Replay, Reserve, ReserveWithStop};
    if replay {
        return Replay;
    }
    if resume && stopped.is_none() {
        return ReadStopped;
    }
    let Some((proposed_uid, proposed_version)) = proposal else {
        return Prepare;
    };
    if let Some((uid, version)) = stopped {
        if uid != proposed_uid || version != proposed_version {
            return Refuse;
        }
        if resume && runtime_loss {
            return match observed_stop {
                None => ObserveStop,
                Some(false) => Reserve,
                Some(true) => ReserveWithStop,
            };
        }
    }
    Reserve
}

/// The claim fields kept stable across ordinary renewal and the settlement read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorkspaceDisplacementClaim<'a> {
    pub stored_claim: WorkspaceStopClaim<'a>,
    pub owner_member: &'a str,
    pub ordinary_holder: &'a str,
    pub ordinary_fence: u64,
    pub operation: &'a str,
    pub phase: &'a str,
    pub fence: u64,
    pub deadline: i64,
    pub revision: u64,
}

// Rule — Settlement uses the exact live numbered and ordinary claims and excludes both pending Workspace cleanup paths.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures workspace_displacement_claim_rule(expected, observed, channel_cleanup, owned_cleanup, accepted)))]
pub fn workspace_displacement_claim(
    expected: WorkspaceDisplacementClaim<'_>,
    observed: Option<WorkspaceDisplacementClaim<'_>>,
    channel_cleanup: bool,
    owned_cleanup: bool,
) -> bool {
    let Some(observed) = observed else {
        return false;
    };
    !channel_cleanup
        && !owned_cleanup
        && workspace_stop_claim_matches(Some(expected.stored_claim), observed.stored_claim, true)
        && expected.owner_member == observed.owner_member
        && expected.ordinary_holder == observed.ordinary_holder
        && expected.ordinary_fence == observed.ordinary_fence
        && expected.operation == observed.operation
        && expected.phase == observed.phase
        && expected.fence == observed.fence
        && expected.deadline == observed.deadline
        && expected.revision == observed.revision
}

/// Facts from the actual retained parent and the stopped provider requested by Revive.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorkspaceRuntimeLossSource<'a> {
    pub binding_generation: Option<u64>,
    pub binding_image: &'a str,
    pub home_identity: &'a str,
    pub boot_id: &'a str,
    pub stopped_image: &'a str,
    pub permit_member: &'a str,
}

// Rule — Stage a Runtime-loss stop only for the exact retained binding, original Pod and admitting Resume permit.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures workspace_runtime_loss_source_rule(runtime_loss_revive, source, stopped, captured, member, stopped_version, permit_version, accepted)))]
pub fn workspace_runtime_loss_source(
    runtime_loss_revive: bool,
    source: WorkspaceRuntimeLossSource<'_>,
    stopped: WorkspacePredecessorIdentity<'_>,
    captured: WorkspacePredecessorIdentity<'_>,
    member: &str,
    stopped_version: &str,
    permit_version: &str,
) -> bool {
    runtime_loss_revive
        && !source.boot_id.is_empty()
        && source.binding_generation == Some(stopped.generation)
        && source.binding_image == source.stopped_image
        && source.home_identity == stopped.home_identity
        && source.permit_member == stopped.member_uid
        && workspace_runtime_loss_predecessor(stopped, captured, member, stopped_version, permit_version)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceInterruptionWrite {
    Refuse,
    CheckStop,
    Publish,
}

// Rule — The locked Workspace must match the claim and its exact physical stop must still authorize interruption.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures workspace_interruption_write_rule(aggregate_matches, disposition, action)))]
pub fn workspace_interruption_write(
    aggregate_matches: bool,
    disposition: Option<WorkspaceDisplacement>,
) -> WorkspaceInterruptionWrite {
    use WorkspaceInterruptionWrite::{CheckStop, Publish, Refuse};
    match (aggregate_matches, disposition) {
        (true, None) => CheckStop,
        (true, Some(WorkspaceDisplacement::SettleInterrupted)) => Publish,
        _ => Refuse,
    }
}

/// Literal data from a Preparing candidate and its persisted initialization pin.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorkspacePinCandidate<'a> {
    pub sandbox: &'a str,
    pub record_sandbox: &'a str,
    pub owner: &'a str,
    pub record_owner: &'a str,
    pub status: &'a str,
    pub kind: &'a str,
    pub operation: &'a str,
    pub target_operation: &'a str,
    pub has_originating_fence: bool,
    pub runtime: WorkspaceRuntimePin<'a>,
}

// Rule — Only a Preparing CreateWorkspace of the same owner with the exact original target participates in the predecessor scan.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures workspace_pin_candidate_rule(candidate, pinned, owner, selected)))]
pub fn workspace_pin_candidate(
    candidate: WorkspacePinCandidate<'_>,
    pinned: WorkspaceRuntimePin<'_>,
    owner: &str,
) -> bool {
    candidate.sandbox == pinned.sandbox_id
        && candidate.record_sandbox == candidate.sandbox
        && candidate.owner == owner
        && candidate.record_owner == candidate.owner
        && candidate.status == "preparing"
        && candidate.kind == "create_workspace"
        && candidate.operation == candidate.target_operation
        && candidate.has_originating_fence
        && workspace_pause_stop(pinned, candidate.runtime)
}

// Rule — An older pinned initialization may use the committed Pause retained by its exact same-Home Revive.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures workspace_historical_pause_rule(pinned, paused, successor_home, pause_matches_lease, pause_precedes_revive, accepted)))]
pub fn workspace_historical_pause(
    pinned: WorkspaceRuntimePin<'_>,
    paused: WorkspaceRuntimePin<'_>,
    successor_home: &str,
    pause_matches_lease: bool,
    pause_precedes_revive: bool,
) -> bool {
    pause_matches_lease
        && pause_precedes_revive
        && successor_home == pinned.home_identity
        && workspace_pause_stop(pinned, paused)
}

// Rule — Replayed Runtime-loss evidence must match this Workspace's claim, exact receipt and original captured Pod.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures workspace_recorded_runtime_loss_rule(claim, recorded, exact_target, exact_stop, expected, actual, accepted)))]
pub fn workspace_recorded_runtime_loss(
    claim: Option<WorkspaceStopClaim<'_>>,
    recorded: WorkspaceStopClaim<'_>,
    exact_target: bool,
    exact_stop: bool,
    expected: WorkspaceCapturedPod<'_>,
    actual: Option<WorkspaceCapturedPod<'_>>,
) -> bool {
    if !workspace_stop_claim_matches(claim, recorded, exact_target) || !exact_stop {
        return false;
    }
    let Some(actual) = actual else {
        return false;
    };
    workspace_pause_stop(expected.runtime, actual.runtime)
        && expected.operation == actual.operation
        && expected.member_uid == actual.member_uid
        && expected.pod_uid == actual.pod_uid
        && expected.request_digest == actual.request_digest
}

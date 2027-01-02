//! Projections for a pinned Workspace after the caller has decoded the stored documents.
//! Mongo reads, BSON decoding, and provider calls stay with the caller.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("displacement_choices_spec.rs");

pub use super::displacement::{
    WorkspaceDisplacement, WorkspacePhysicalAction, WorkspaceRuntimePin, WorkspaceStopClaim,
};

/// Pod fields already taken from the provider observation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ObservedPod<'a> {
    pub sandbox_id: &'a str,
    pub runtime_id: &'a str,
    pub generation: u64,
    pub boot_id: &'a str,
    pub home_identity: &'a str,
    pub member_uid: &'a str,
    pub pod_uid: &'a str,
    pub request_digest: &'a str,
}

// Rule — Compare the caller operation with the saved target operation on the parent pin.
// A missing retained member is the empty string.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_pod_for_effect_rule(operation, recorded_operation, parent_id, saved_runtime_id, saved_generation, saved_boot_id, saved_home_identity, retained_member, pod, result)))]
pub fn workspace_pod_for_effect(
    operation: &str,
    recorded_operation: &str,
    parent_id: &str,
    saved_runtime_id: &str,
    saved_generation: u64,
    saved_boot_id: &str,
    saved_home_identity: &str,
    retained_member: Option<&str>,
    pod: ObservedPod<'_>,
) -> bool {
    let member = match retained_member {
        Some(uid) => uid,
        None => "",
    };
    super::displacement::workspace_capture_matches(
        operation,
        WorkspaceRuntimePin {
            sandbox_id: parent_id,
            runtime_id: saved_runtime_id,
            generation: saved_generation,
            boot_id: saved_boot_id,
            home_identity: saved_home_identity,
        },
        member,
        super::displacement::WorkspaceCapturedPod {
            operation: recorded_operation,
            runtime: WorkspaceRuntimePin {
                sandbox_id: pod.sandbox_id,
                runtime_id: pod.runtime_id,
                generation: pod.generation,
                boot_id: pod.boot_id,
                home_identity: pod.home_identity,
            },
            member_uid: pod.member_uid,
            pod_uid: pod.pod_uid,
            request_digest: pod.request_digest,
        },
    )
}

// Rule — Project the stopped provider and the captured Pod into the runtime-loss predecessor rule.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stopped_predecessor_matches_rule(stopped_member, stopped_generation, stopped_home, stopped_request, captured_member, captured_generation, captured_home, captured_request, retained_member, stopped_version, permit_version, result)))]
pub fn stopped_predecessor_matches(
    stopped_member: &str,
    stopped_generation: u64,
    stopped_home: &str,
    stopped_request: &str,
    captured_member: &str,
    captured_generation: u64,
    captured_home: &str,
    captured_request: &str,
    retained_member: &str,
    stopped_version: &str,
    permit_version: &str,
) -> bool {
    super::displacement::workspace_runtime_loss_predecessor(
        super::displacement::WorkspacePredecessorIdentity {
            member_uid: stopped_member,
            generation: stopped_generation,
            home_identity: stopped_home,
            request_sha256: stopped_request,
        },
        super::displacement::WorkspacePredecessorIdentity {
            member_uid: captured_member,
            generation: captured_generation,
            home_identity: captured_home,
            request_sha256: captured_request,
        },
        retained_member,
        stopped_version,
        permit_version,
    )
}

/// Runtime fields kept after a Pause binding gate.
/// The runtime id comes from the binding. The other fields come from the proof runtime.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PauseRuntimeProjection<'a> {
    pub sandbox_id: &'a str,
    pub runtime_id: &'a str,
    pub generation: u64,
    pub boot_id: &'a str,
    pub home_identity: &'a str,
}

// Rule — Keep the binding runtime id and the proof runtime's sandbox, generation, boot, and home.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_runtime_projection_rule(binding_runtime_id, proof_sandbox_id, proof_generation, proof_boot_id, proof_home_identity, result)))]
pub fn pause_runtime_projection<'a>(
    binding_runtime_id: &'a str,
    proof_sandbox_id: &'a str,
    proof_generation: u64,
    proof_boot_id: &'a str,
    proof_home_identity: &'a str,
) -> PauseRuntimeProjection<'a> {
    PauseRuntimeProjection {
        sandbox_id: proof_sandbox_id,
        runtime_id: binding_runtime_id,
        generation: proof_generation,
        boot_id: proof_boot_id,
        home_identity: proof_home_identity,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinnedClause {
    SandboxId,
    StatusPreparing,
    SandboxIdLiteral,
    RecordSandboxEqualsSandbox,
    OwnerLiteral,
    RecordOwnerEqualsOwner,
    StatusEqualsPreparing,
    KindCreateWorkspace,
    TargetOperationEqualsLease,
    RuntimeLiteral,
    GenerationSigned,
    BootLiteral,
    HomeLiteral,
    FenceTypeIntOrLong,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PinnedInitializationSelector<'a> {
    pub sandbox_id: &'a str,
    pub owner: &'a str,
    pub status: &'a str,
    pub op_kind: &'a str,
    pub runtime_id: &'a str,
    pub generation: i64,
    pub boot_id: &'a str,
    pub home_identity: &'a str,
    pub clauses: [PinnedClause; 14],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinnedInitialization<'a> {
    Selector(PinnedInitializationSelector<'a>),
    GenerationExceedsBsonRange,
}

// Rule — Select the preparing CreateWorkspace pin, or refuse a generation that does not fit a BSON integer.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pinned_initialization_selector_rule(owner, predecessor, result)))]
pub fn pinned_initialization_selector<'a>(
    owner: &'a str,
    predecessor: WorkspaceRuntimePin<'a>,
) -> PinnedInitialization<'a> {
    if predecessor.generation <= i64::MAX as u64 {
        PinnedInitialization::Selector(PinnedInitializationSelector {
            sandbox_id: predecessor.sandbox_id,
            owner,
            status: "preparing",
            op_kind: "create_workspace",
            runtime_id: predecessor.runtime_id,
            generation: predecessor.generation as i64,
            boot_id: predecessor.boot_id,
            home_identity: predecessor.home_identity,
            clauses: [
                PinnedClause::SandboxId,
                PinnedClause::StatusPreparing,
                PinnedClause::SandboxIdLiteral,
                PinnedClause::RecordSandboxEqualsSandbox,
                PinnedClause::OwnerLiteral,
                PinnedClause::RecordOwnerEqualsOwner,
                PinnedClause::StatusEqualsPreparing,
                PinnedClause::KindCreateWorkspace,
                PinnedClause::TargetOperationEqualsLease,
                PinnedClause::RuntimeLiteral,
                PinnedClause::GenerationSigned,
                PinnedClause::BootLiteral,
                PinnedClause::HomeLiteral,
                PinnedClause::FenceTypeIntOrLong,
            ],
        })
    } else {
        PinnedInitialization::GenerationExceedsBsonRange
    }
}

/// Physical stop after the caller has decoded it, or the decode itself did not yield a stop.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordedPhysical<'a> {
    Unreadable,
    Pause(Option<WorkspaceRuntimePin<'a>>),
    Other,
}

// Rule — An unreadable stop is not a recorded Pause. A Pause uses its projected pin, and any other physical stop uses an empty pin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pinned_pause_is_recorded_rule(physical, expected, recorded, exact_target, pinned, outer, result)))]
pub fn pinned_pause_is_recorded(
    physical: RecordedPhysical<'_>,
    expected: Option<WorkspaceStopClaim<'_>>,
    recorded: WorkspaceStopClaim<'_>,
    exact_target: bool,
    pinned: WorkspaceRuntimePin<'_>,
    outer: WorkspaceRuntimePin<'_>,
) -> bool {
    let RecordedPhysical::Pause(observed) = physical else {
        return false;
    };
    let physical_pin = observed;
    super::displacement::workspace_recorded_pause(
        expected,
        recorded,
        exact_target,
        pinned,
        outer,
        physical_pin,
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeasePhase {
    Executing,
    FencingRollback,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimedClause {
    AdmissionId,
    AdmissionFence,
    AdmissionStatusPreparing,
    WorkspaceClaim,
    Revision,
    Operation,
    KindCreateWorkspace,
    OwnerMember,
    Phase,
    Deadline,
    OriginatingFence,
    ChannelReuseAbsent,
    OwnedCleanupAbsent,
    LiveOperationClaim,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClaimedEffectSelector<'a> {
    pub id: &'a str,
    pub op_fence: u64,
    pub status: &'a str,
    pub revision: i64,
    pub operation: &'a str,
    pub op_kind: &'a str,
    pub owner_member: &'a str,
    pub phase: LeasePhase,
    pub deadline_at_ms: i64,
    pub originating_fence: i64,
    pub clauses: [ClaimedClause; 14],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimedEffect<'a> {
    Selector(ClaimedEffectSelector<'a>),
    RevisionExceedsBsonRange,
    FenceExceedsBsonRange,
}

// Rule — Sign the claim revision before the originating fence. The admission status is preparing and the kind is create_workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claimed_effect_selector_rule(id, revision, operation, owner_member, phase, deadline_at_ms, op_fence, originating_fence, result)))]
pub fn claimed_effect_selector<'a>(
    id: &'a str,
    revision: u64,
    operation: &'a str,
    owner_member: &'a str,
    phase: LeasePhase,
    deadline_at_ms: i64,
    op_fence: u64,
    originating_fence: u64,
) -> ClaimedEffect<'a> {
    if revision > i64::MAX as u64 {
        return ClaimedEffect::RevisionExceedsBsonRange;
    }
    if originating_fence > i64::MAX as u64 {
        return ClaimedEffect::FenceExceedsBsonRange;
    }
    ClaimedEffect::Selector(ClaimedEffectSelector {
        id,
        op_fence,
        status: "preparing",
        revision: revision as i64,
        operation,
        op_kind: "create_workspace",
        owner_member,
        phase,
        deadline_at_ms,
        originating_fence: originating_fence as i64,
        clauses: [
            ClaimedClause::AdmissionId,
            ClaimedClause::AdmissionFence,
            ClaimedClause::AdmissionStatusPreparing,
            ClaimedClause::WorkspaceClaim,
            ClaimedClause::Revision,
            ClaimedClause::Operation,
            ClaimedClause::KindCreateWorkspace,
            ClaimedClause::OwnerMember,
            ClaimedClause::Phase,
            ClaimedClause::Deadline,
            ClaimedClause::OriginatingFence,
            ClaimedClause::ChannelReuseAbsent,
            ClaimedClause::OwnedCleanupAbsent,
            ClaimedClause::LiveOperationClaim,
        ],
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BsonRangeField {
    StoppedRuntimeGeneration,
    WorkspaceClaimRevision,
    WorkspaceOriginatingFence,
}

// Rule — Use the original BSON integer-range text for the stopped generation, the claim revision, and the originating fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures range_refusal_text_rule(field, result)))]
pub fn range_refusal_text(field: BsonRangeField) -> &'static str {
    match field {
        BsonRangeField::StoppedRuntimeGeneration => {
            "stopped Runtime generation exceeds the BSON integer range"
        }
        BsonRangeField::WorkspaceClaimRevision => {
            "Workspace claim revision exceeds the BSON integer range"
        }
        BsonRangeField::WorkspaceOriginatingFence => {
            "Workspace originating fence exceeds the BSON integer range"
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoredAdmissionFailure {
    Domain,
    Driver,
    Retry,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportedAdmissionFailure {
    Domain,
    Unavailable,
}

// Rule — Keep a domain admission refusal. Report a driver or retry refusal as unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claimed_effect_failure_rule(source, result)))]
pub fn claimed_effect_failure(source: StoredAdmissionFailure) -> ReportedAdmissionFailure {
    match source {
        StoredAdmissionFailure::Domain => ReportedAdmissionFailure::Domain,
        StoredAdmissionFailure::Driver | StoredAdmissionFailure::Retry => {
            ReportedAdmissionFailure::Unavailable
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CurrentRead {
    Ready,
    NotReady,
    Failed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopShape {
    Absent,
    NotDocument,
    Document,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhysicalClass<'a> {
    Pause(Option<WorkspaceRuntimePin<'a>>),
    Replacement,
    Loss { member: Option<&'a str> },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhysicalPath {
    Pause,
    Replacement,
    Loss,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhysicalFollowup {
    Accept,
    Conflict,
    CheckReplacement,
    CheckPermit,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObserveStep {
    Conflict,
    Continue,
    DecodeTarget,
    ReadCurrentTarget,
    DecodeCurrentDocument,
    CurrentAbsent,
    ReturnCurrentFailure,
    MissingStop,
    CorruptStopDocument,
    DecodeStop,
    DecodePhysical,
    UsePause,
    ReadReplacementPod,
    ConflictBeforePod,
    ReadLossPod,
}

// Rule — A foreign parent conflicts before a retiring parent continues. An absent target continues. A present undecoded target is decoded.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observe_target_presence_rule(workspace_sandbox, workspace_owner, parent_sandbox, parent_owner, status, target_key_present, operation, result)))]
pub fn observe_target_presence(
    workspace_sandbox: &str,
    workspace_owner: &str,
    parent_sandbox: &str,
    parent_owner: &str,
    status: cma_sandbox_domain::status::SandboxStatus,
    target_key_present: bool,
    operation: &str,
) -> ObserveStep {
    let target = if target_key_present { Some(None) } else { None };
    match super::displacement::workspace_observation(
        (workspace_sandbox, workspace_owner),
        (parent_sandbox, parent_owner),
        status,
        target,
        operation,
    ) {
        super::displacement::WorkspaceObservation::Conflict => ObserveStep::Conflict,
        super::displacement::WorkspaceObservation::Continue => ObserveStep::Continue,
        super::displacement::WorkspaceObservation::Decode => ObserveStep::DecodeTarget,
        super::displacement::WorkspaceObservation::CheckStop => {
            unreachable!("the target has not been decoded")
        }
    }
}

// Rule — Only the exact saved operation continues to the current target. Every other observation conflicts.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observe_decoded_target_rule(workspace_sandbox, workspace_owner, parent_sandbox, parent_owner, status, saved_operation, operation, result)))]
pub fn observe_decoded_target(
    workspace_sandbox: &str,
    workspace_owner: &str,
    parent_sandbox: &str,
    parent_owner: &str,
    status: cma_sandbox_domain::status::SandboxStatus,
    saved_operation: &str,
    operation: &str,
) -> ObserveStep {
    match super::displacement::workspace_observation(
        (workspace_sandbox, workspace_owner),
        (parent_sandbox, parent_owner),
        status,
        Some(Some(saved_operation)),
        operation,
    ) {
        super::displacement::WorkspaceObservation::CheckStop => ObserveStep::ReadCurrentTarget,
        super::displacement::WorkspaceObservation::Conflict
        | super::displacement::WorkspaceObservation::Continue
        | super::displacement::WorkspaceObservation::Decode => ObserveStep::Conflict,
    }
}

// Rule — A document is decoded. SandboxNotReady is an absent current target. Any other refusal is returned.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observe_current_target_rule(read, result)))]
pub fn observe_current_target(read: CurrentRead) -> ObserveStep {
    match read {
        CurrentRead::Ready => ObserveStep::DecodeCurrentDocument,
        CurrentRead::NotReady => ObserveStep::CurrentAbsent,
        CurrentRead::Failed => ObserveStep::ReturnCurrentFailure,
    }
}

// Rule — An absent stop settles without one. A non-document stop is corrupt. A document is decoded.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observe_stop_shape_rule(shape, result)))]
pub fn observe_stop_shape(shape: StopShape) -> ObserveStep {
    match shape {
        StopShape::Absent => ObserveStep::MissingStop,
        StopShape::NotDocument => ObserveStep::CorruptStopDocument,
        StopShape::Document => ObserveStep::DecodeStop,
    }
}

// Rule — The decoded stop must carry this Workspace, owner, originating fence, and target.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observe_stop_claim_rule(expected, recorded, exact_target, result)))]
pub fn observe_stop_claim(
    expected: Option<WorkspaceStopClaim<'_>>,
    recorded: WorkspaceStopClaim<'_>,
    exact_target: bool,
) -> ObserveStep {
    if super::displacement::workspace_stop_claim_matches(expected, recorded, exact_target) {
        ObserveStep::DecodePhysical
    } else {
        ObserveStep::Conflict
    }
}

// Rule — A missing native member on Runtime loss conflicts before the Pod is read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observe_physical_entry_rule(class, result)))]
pub fn observe_physical_entry(class: PhysicalClass<'_>) -> ObserveStep {
    match class {
        PhysicalClass::Pause(_) => ObserveStep::UsePause,
        PhysicalClass::Replacement => ObserveStep::ReadReplacementPod,
        PhysicalClass::Loss { member: None } => ObserveStep::ConflictBeforePod,
        PhysicalClass::Loss { member: Some(_) } => ObserveStep::ReadLossPod,
    }
}

// Rule — Pause and a completed recheck accept only an acceptance. Replacement rechecks a replacement, and Runtime loss rechecks a permit, before that acceptance.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observe_physical_followup_rule(path, action, rechecked, result)))]
pub fn observe_physical_followup(
    path: PhysicalPath,
    action: WorkspacePhysicalAction,
    rechecked: bool,
) -> PhysicalFollowup {
    match path {
        PhysicalPath::Pause => {
            if matches!(action, WorkspacePhysicalAction::Accept) {
                PhysicalFollowup::Accept
            } else {
                PhysicalFollowup::Conflict
            }
        }
        PhysicalPath::Replacement => {
            if !rechecked && matches!(action, WorkspacePhysicalAction::CheckReplacement) {
                PhysicalFollowup::CheckReplacement
            } else if matches!(action, WorkspacePhysicalAction::Accept) {
                PhysicalFollowup::Accept
            } else {
                PhysicalFollowup::Conflict
            }
        }
        PhysicalPath::Loss => {
            if !rechecked && matches!(action, WorkspacePhysicalAction::CheckPermit) {
                PhysicalFollowup::CheckPermit
            } else if matches!(action, WorkspacePhysicalAction::Accept) {
                PhysicalFollowup::Accept
            } else {
                PhysicalFollowup::Conflict
            }
        }
    }
}

// Rule — A decoded target is present. Continue, wait, or settle from that pin and the current and stopped runtimes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observe_displacement_rule(pinned, current, stopped, result)))]
pub fn observe_displacement(
    pinned: WorkspaceRuntimePin<'_>,
    current: Option<WorkspaceRuntimePin<'_>>,
    stopped: Option<WorkspaceRuntimePin<'_>>,
) -> WorkspaceDisplacement {
    super::displacement::workspace_displacement(Some(pinned), current, stopped)
}

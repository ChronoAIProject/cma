//! Decide what a cold Create may record while it runs and what its publication accepts.

use crate::create_rollback::cold_receiver_rules::{receiver_runtime_is_current, ReceiverRuntime};
use cma_kit_mongo::guarded::TransitionOutcome;
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};
use cma_sandbox_domain::OpExecPhase;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Rule — Only a Create in rollback asks whether anything was sent. An unanswered send counts from the deadline on.
#[cfg_attr(verus_keep_ghost, verus_spec(window => ensures rollback_window_rule(phase, window)))]
pub fn rollback_window(phase: OpExecPhase) -> Option<&'static str> {
    match phase {
        OpExecPhase::FencingRollback => Some("$gte"),
        OpExecPhase::Executing => None,
    }
}

/// What the held row says about the first send of a Create in rollback.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UndispatchedStep {
    Refuse,
    Confirm,
    /// The Home was requested and never bound. A pool claim may still exist.
    ReadClaims,
}

/// Rule — Without a held row nothing is confirmed. A row without a marker confirms at once. With a marker the Home must still be unbound.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    requires has_marker == Some(true) ==> home_is_unbound.requires(()) && one_late(home_is_unbound),
    ensures undispatched_step_rule(has_marker, home_is_unbound, step)
))]
pub fn undispatched_step<E>(
    has_marker: Option<bool>,
    home_is_unbound: impl FnOnce() -> Result<bool, E>,
) -> Result<UndispatchedStep, E> {
    match has_marker {
        None => Ok(UndispatchedStep::Refuse),
        Some(false) => Ok(UndispatchedStep::Confirm),
        Some(true) => match home_is_unbound() {
            Ok(true) => Ok(UndispatchedStep::ReadClaims),
            Ok(false) => Ok(UndispatchedStep::Refuse),
            Err(error) => Err(error),
        },
    }
}

/// Rule — A retry reuses the time of the committed publication. Without a committed row the proposed time stands.
#[cfg_attr(verus_keep_ghost, verus_spec(time => ensures publication_time_rule(stored, proposed, time)))]
pub fn publication_time<'a, E>(
    stored: Option<Result<&'a str, E>>,
    proposed: &'a str,
) -> Result<&'a str, E> {
    match stored {
        None => Ok(proposed),
        Some(stored) => stored,
    }
}

/// The scheduling state of a Create.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateWork<A, X, R, L> {
    pub authority_protocol: Option<A>,
    pub execution: Option<X>,
    pub prepared_installation_digest: Option<String>,
    pub retirement_credential_recovery: Option<R>,
    pub ready_at: String,
    pub next_fence: u64,
    pub attempts: u32,
    pub lease: Option<L>,
}

/// Rule — The settled Create keeps its protocol, its execution, its installation proof and its next fence. Its lease, its attempts and its recovery end.
#[cfg_attr(verus_keep_ghost, verus_spec(settled => ensures settled_work_rule(current, ready_at, settled)))]
pub fn settled_work<A, X, R, L>(
    current: CreateWork<A, X, R, L>,
    ready_at: String,
) -> CreateWork<A, X, R, L> {
    CreateWork {
        authority_protocol: current.authority_protocol,
        execution: current.execution,
        prepared_installation_digest: current.prepared_installation_digest,
        retirement_credential_recovery: None,
        ready_at,
        next_fence: current.next_fence,
        attempts: 0,
        lease: None,
    }
}

/// Rule — The prepared Workspace starts one fence before its Create. Fence 1 stays with the historical admission that also starts at 1.
#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures prepared_child_fence_rule(create_origin, fence)))]
pub fn prepared_child_fence(create_origin: u64) -> u64 {
    if create_origin == 1 {
        1
    } else if create_origin > 2 {
        create_origin - 1
    } else {
        2
    }
}

/// The lease that a prepared Workspace holds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct PreparedLease<'a> {
    pub operation_id: &'a str,
    pub kind: MajorOpKind,
    pub fence: u64,
    pub origin_fence: u64,
    pub phase: OpExecPhase,
}

/// Rule — A prepared Workspace belongs to this Create only under the derived operation, untouched since its admission.
#[cfg_attr(verus_keep_ghost, verus_spec(own => ensures prepared_workspace_rule(lease, operation_id, create_origin, own)))]
pub fn prepared_workspace_is_own(
    lease: PreparedLease<'_>,
    operation_id: &str,
    create_origin: u64,
) -> bool {
    let admitted = prepared_child_fence(create_origin);
    lease.operation_id == operation_id
        && matches!(lease.kind, MajorOpKind::CreateWorkspace)
        && lease.fence == admitted
        && lease.origin_fence == admitted
        && matches!(lease.phase, OpExecPhase::Executing)
}

/// What an Agent shows before its first start.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct StartingAgent {
    pub status: AgentStatus,
    pub stop_requested: bool,
    pub has_conversation: bool,
    pub has_runtime_generation: bool,
}

/// Rule — A prepared Agent is published only from its untouched start under its own lease.
#[cfg_attr(verus_keep_ghost, verus_spec(unpublished =>
    requires holds_lease.requires(()), one_late(holds_lease),
    ensures unpublished_agent_rule(agent, holds_lease, unpublished)
))]
pub fn agent_is_unpublished(agent: StartingAgent, holds_lease: impl FnOnce() -> bool) -> bool {
    holds_lease()
        && matches!(agent.status, AgentStatus::Starting)
        && !agent.stop_requested
        && !agent.has_conversation
        && !agent.has_runtime_generation
}

/// How the profile of a prepared Agent compares with the published one.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublishedProfile {
    Same,
    Changed,
    /// The recorded digest is not the digest of the recorded content.
    Corrupt,
}

/// Rule — Only the same profile is read. A different one is corrupt when its digest denies its own content, and a conflict otherwise.
#[cfg_attr(verus_keep_ghost, verus_spec(profile =>
    requires same.requires((stored, expected)), one_comparison(same, stored, expected),
        same.ensures((stored, expected), false) ==> content_digest.requires(()) && one_text(content_digest),
    ensures published_profile_rule(stored, expected, same, recorded_digest, content_digest, profile)
))]
pub fn published_profile<T, E>(
    stored: T,
    expected: T,
    same: impl FnOnce(T, T) -> bool,
    recorded_digest: &str,
    content_digest: impl FnOnce() -> Result<String, E>,
) -> Result<PublishedProfile, E> {
    if same(stored, expected) {
        return Ok(PublishedProfile::Same);
    }
    match content_digest() {
        Ok(digest) => {
            if recorded_digest == digest.as_str() {
                Ok(PublishedProfile::Changed)
            } else {
                Ok(PublishedProfile::Corrupt)
            }
        }
        Err(error) => Err(error),
    }
}

/// Rule — The answer to the original request is stored only with the Home that it returned.
#[cfg_attr(verus_keep_ghost, verus_spec(own =>
    requires accepted ==> same.requires((answered, home)) && one_comparison(same, answered, home),
    ensures answered_home_rule(accepted, answered, home, same, own)
))]
pub fn answered_home_is_own<H>(
    accepted: bool,
    answered: H,
    home: H,
    same: impl FnOnce(H, H) -> bool,
) -> bool {
    accepted && same(answered, home)
}

/// What the row must hold before a dispatched Home is stored.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeWritePlan<A> {
    /// Either marker and no recorded answer.
    EitherMarker,
    /// The marker of a single request, with no recorded answer or with this one. The answer is stored too.
    SingleMarker(A),
    Refuse,
}

/// Rule — A Home without an answer takes either marker while no answer is recorded. Its own answer takes only the marker of a single request and is stored with it. Every other answer is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    requires answer matches Some(answer) ==> is_own.requires((answer,)) && one_judgement(is_own, answer),
    ensures home_write_rule(answer, is_own, plan)
))]
pub fn home_write_plan<A: Copy>(
    answer: Option<A>,
    is_own: impl FnOnce(A) -> bool,
) -> HomeWritePlan<A> {
    match answer {
        None => HomeWritePlan::EitherMarker,
        Some(answer) => {
            if is_own(answer) {
                HomeWritePlan::SingleMarker(answer)
            } else {
                HomeWritePlan::Refuse
            }
        }
    }
}

/// Rule — The answer of the provider is kept on its own whenever the progress was not written.
#[cfg_attr(verus_keep_ghost, verus_spec(kept => ensures late_answer_rule(written, kept)))]
pub fn late_answer_is_kept(written: Option<TransitionOutcome>) -> bool {
    !matches!(written, Some(TransitionOutcome::Applied))
}

/// Rule — A Create whose answer finds no custody is superseded. Any other late answer leaves the first result as it was.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures late_answer_result_rule(written, retained, answer)))]
pub fn late_answer_result<T>(
    written: Result<TransitionOutcome, T>,
    retained: TransitionOutcome,
) -> Result<TransitionOutcome, T> {
    match retained {
        TransitionOutcome::Superseded => Ok(TransitionOutcome::Superseded),
        TransitionOutcome::Applied | TransitionOutcome::StaleFence => written,
    }
}

/// The aggregate that a cold Create wants to store next.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct ColdProgress<'a> {
    pub phase: OpExecPhase,
    pub sandbox_id: &'a str,
    pub runtime_generation: u64,
    pub stored_revision: u64,
    pub next_sandbox_id: &'a str,
    pub next_status: SandboxStatus,
    pub next_revision: u64,
    pub next_runtime: Option<ReceiverRuntime<'a>>,
}

/// Rule — Only an executing Create writes, before its deadline, the next revision of its own provisioning Sandbox. A runtime must have its generation and an exact boot.
#[cfg_attr(verus_keep_ghost, verus_spec(window => ensures cold_progress_rule(progress, window)))]
pub fn cold_progress_window(progress: ColdProgress<'_>) -> Option<&'static str> {
    let runtime_is_own = match progress.next_runtime {
        Some(runtime) => receiver_runtime_is_current(runtime, progress.runtime_generation),
        None => true,
    };
    if matches!(progress.phase, OpExecPhase::Executing)
        && progress.next_sandbox_id == progress.sandbox_id
        && matches!(progress.next_status, SandboxStatus::Provisioning)
        && progress.stored_revision < u64::MAX
        && progress.next_revision == progress.stored_revision + 1
        && runtime_is_own
    {
        Some("$lt")
    } else {
        None
    }
}

/// How the progress write treats the release that its caller observed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReleaseRoute<R> {
    /// The write must find a Sandbox without a Home.
    pub initial_home: bool,
    /// The write shares one transaction with the fence of this release.
    pub fenced: Option<R>,
}

/// Rule — A write against a release binds only the first Home. It fences the release when this store keeps release lanes.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures release_route_rule(release, has_lanes, route)))]
pub fn release_route<R>(release: Option<R>, has_lanes: bool) -> ReleaseRoute<R> {
    match release {
        None => ReleaseRoute {
            initial_home: false,
            fenced: None,
        },
        Some(release) => ReleaseRoute {
            initial_home: true,
            fenced: if has_lanes { Some(release) } else { None },
        },
    }
}

/// The result of one step of the fenced progress write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgressStep {
    /// The driver failed before any commit.
    Failed {
        transient: bool,
    },
    Written(TransitionOutcome),
    /// The release or the store refused the write.
    Refused,
    Committed,
    CommitAborted,
    CommitUncertain,
}

/// What follows one step.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgressNext {
    Commit,
    Applied,
    ReturnRefusal,
    TryAgain,
    ReturnFailure,
    Unresolved,
}

/// Rule — Only an attempt that is known to have no effect is repeated, within the bound. An uncertain commit is never repeated.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures progress_next_rule(step, attempt, attempts, next)))]
pub fn progress_next(step: ProgressStep, attempt: usize, attempts: usize) -> ProgressNext {
    let may_repeat = attempt < attempts && attempts - attempt > 1;
    match step {
        ProgressStep::Failed { transient } => {
            if transient && may_repeat {
                ProgressNext::TryAgain
            } else {
                ProgressNext::ReturnFailure
            }
        }
        ProgressStep::Written(TransitionOutcome::Applied) => ProgressNext::Commit,
        ProgressStep::Written(TransitionOutcome::Superseded | TransitionOutcome::StaleFence)
        | ProgressStep::Refused => ProgressNext::ReturnRefusal,
        ProgressStep::Committed => ProgressNext::Applied,
        ProgressStep::CommitAborted => {
            if may_repeat {
                ProgressNext::TryAgain
            } else {
                ProgressNext::Unresolved
            }
        }
        ProgressStep::CommitUncertain => ProgressNext::Unresolved,
    }
}

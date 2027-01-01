use cma_kit_mongo::integer::signed_value;
use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind},
    status::AgentStatus,
    OpExecPhase,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Admission can happen on a member that does not own the parent's shard.
// An initial claim fills this vacancy under fence 1. A takeover after an
// actual dispatch must advance the fence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const STARTUP_UNCLAIMED: &str = "unclaimed";

// Rule — A compact Home receipt can reuse the attachment receipt only for the same volume.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures compact_home_receipt_rule(compact, attachment, matches)))]
pub fn compact_home_receipt_matches(compact: &str, attachment: &str) -> bool {
    compact == attachment
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StartupIdentity<'a> {
    Recorded(&'a str),
    Ingress {
        owner: &'a str,
        route: &'static str,
        key: &'a str,
    },
}

/// Use a recorded lifecycle key first. Otherwise derive from the original ingress scope.
#[cfg_attr(verus_keep_ghost, verus_spec(identity => ensures startup_identity_rule(lifecycle, owner, key, identity)))]
pub fn startup_identity<'a>(
    lifecycle: Option<&'a str>,
    owner: &'a str,
    key: &'a str,
) -> StartupIdentity<'a> {
    match lifecycle {
        Some(id) => StartupIdentity::Recorded(id),
        None => StartupIdentity::Ingress {
            owner,
            route: "start_agent",
            key,
        },
    }
}

/// An initial Agent lease must be the exact executing StartAgent reservation at fence one.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures prepared_agent_lease_rule(expected, observed, matches)))]
pub fn prepared_agent_lease_matches(expected: &str, observed: &LeaseObservation<'_>) -> bool {
    observed.id == expected
        && matches!(observed.kind, MajorOpKind::StartAgent)
        && observed.fence == 1
        && observed.origin == 1
        && matches!(observed.phase, OpExecPhase::Executing)
}

/// A failed startup may settle only a Starting child of the same lifecycle parent.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures startup_lineage_rule(parent, agent, status, matches)))]
pub fn startup_lineage_matches(
    parent: (&str, &str, Option<&str>),
    agent: (&str, &str, Option<&str>),
    status: AgentStatus,
) -> bool {
    parent.0 == agent.0
        && parent.1 == agent.1
        && matches!((parent.2, agent.2), (Some(parent), Some(agent)) if parent == agent)
        && matches!(status, AgentStatus::Starting)
}

/// A startup receipt must name its exact child, and a hold requires a receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures startup_receipt_rule(agent, receipt_agent, has_hold, matches)))]
pub fn startup_receipt_matches(agent: &str, receipt_agent: Option<&str>, has_hold: bool) -> bool {
    match receipt_agent {
        Some(id) => id == agent,
        None => !has_hold,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StartupFailureRoute {
    Original,
    RequireNoRuntimeEffects { class: &'static str },
    Conflict,
}

/// A cold provision can fail a child only before that child's initial claim.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures startup_failure_route_rule(parent_kind, child_holder, route)))]
pub fn startup_failure_route(
    parent_kind: Option<MajorOpKind>,
    child_holder: &str,
) -> StartupFailureRoute {
    match parent_kind {
        Some(MajorOpKind::ProvisionSandbox) if child_holder == STARTUP_UNCLAIMED => {
            StartupFailureRoute::RequireNoRuntimeEffects {
                class: "agent_parent_failed",
            }
        }
        Some(MajorOpKind::ProvisionSandbox) => StartupFailureRoute::Conflict,
        _ => StartupFailureRoute::Original,
    }
}

/// The settled Agent update and its guard use different revisions.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StartupWriteAuthority<'a> {
    pub operation_id: &'a str,
    pub fence: i64,
    pub settled_revision: i64,
    pub current_revision: i64,
}

/// Preserve the observed operation ID and require all three BSON numbers to fit.
#[cfg_attr(verus_keep_ghost, verus_spec(authority =>
    ensures startup_write_authority_rule(operation_id, fence, settled_revision, current_revision, authority),
))]
pub fn startup_write_authority(
    operation_id: &str,
    fence: u64,
    settled_revision: u64,
    current_revision: u64,
) -> Option<StartupWriteAuthority<'_>> {
    Some(StartupWriteAuthority {
        operation_id,
        fence: signed_value(fence)?,
        settled_revision: signed_value(settled_revision)?,
        current_revision: signed_value(current_revision)?,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StartupPublication<W, E, C> {
    WriteAgent(W),
    AppendParentEvent(E),
    SettleCommand(C),
}

/// Publish the guarded Agent update, then the parent event, then any command receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(steps =>
    ensures startup_publication_rule(write, event, command, steps),
))]
pub fn startup_publication<W, E, C>(
    write: W,
    event: E,
    command: Option<C>,
) -> [Option<StartupPublication<W, E, C>>; 3] {
    let settlement = match command {
        Some(command) => Some(StartupPublication::SettleCommand(command)),
        None => None,
    };
    [
        Some(StartupPublication::WriteAgent(write)),
        Some(StartupPublication::AppendParentEvent(event)),
        settlement,
    ]
}

/// A detached Home requires cold provisioning, no competing observation, and native authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures detached_home_route_rule(kind, has_observed, detached, result),
))]
pub fn detached_home_route<D, A>(
    kind: MajorOpKind,
    has_observed: bool,
    detached: Option<(D, Option<A>)>,
) -> Result<Option<(D, A)>, ()> {
    match detached {
        None => Ok(None),
        Some((home, Some(authority)))
            if matches!(kind, MajorOpKind::ProvisionSandbox) && !has_observed =>
        {
            Ok(Some((home, authority)))
        }
        Some(_) => Err(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RollbackHomeCandidate<H> {
    pub home: H,
    pub released: bool,
    pub has_receipt: bool,
    pub has_native_pool: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OrdinaryHomeRoute<H, R> {
    Bind(H, R),
    Release(H),
    Keep,
    Conflict,
}

/// Bind or release only a pending, non-pool Home. An outstanding observation waits.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures ordinary_home_route_rule(current, observed, result),
))]
pub fn ordinary_home_route<H, R>(
    current: Option<RollbackHomeCandidate<H>>,
    observed: Option<Option<R>>,
) -> OrdinaryHomeRoute<H, R> {
    let pending = match current {
        Some(candidate)
            if !candidate.released && !candidate.has_receipt && !candidate.has_native_pool =>
        {
            Some(candidate.home)
        }
        _ => None,
    };
    match (pending, observed) {
        (Some(home), Some(Some(receipt))) => OrdinaryHomeRoute::Bind(home, receipt),
        (Some(home), None) => OrdinaryHomeRoute::Release(home),
        (Some(_), Some(None)) | (None, None) => OrdinaryHomeRoute::Keep,
        (None, Some(_)) => OrdinaryHomeRoute::Conflict,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DetachedStoredHome<H> {
    Install,
    CheckRequest(H),
    CheckReceipt(H),
    Conflict,
}

/// Choose which stored Home field has to match before retaining detached authority.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures detached_stored_home_rule(current, action),
))]
pub fn detached_stored_home<H>(current: Option<RollbackHomeCandidate<H>>) -> DetachedStoredHome<H> {
    match current {
        None => DetachedStoredHome::Install,
        Some(candidate) if candidate.released || candidate.has_native_pool => {
            DetachedStoredHome::Conflict
        }
        Some(candidate) if candidate.has_receipt => {
            DetachedStoredHome::CheckReceipt(candidate.home)
        }
        Some(candidate) => DetachedStoredHome::CheckRequest(candidate.home),
    }
}

/// Require both coordinates on the same recorded native Sandbox member.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures detached_cleanup_member_rule(member, retained, matches),
))]
pub fn detached_cleanup_member_matches(member: (&str, &str), retained: (&str, &str)) -> bool {
    member.0 == retained.0 && member.1 == retained.1
}

/// Rule — A failed startup needs the exact Starting child, its prepared lease and its own receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    ensures startup_child_rule(parent, agent, status, lease_matches, receipt, admitted),
))]
pub fn startup_child_admitted(
    parent: (&str, &str, Option<&str>),
    agent: (&str, &str, Option<&str>),
    status: AgentStatus,
    lease_matches: bool,
    receipt: (&str, Option<&str>, bool),
) -> bool {
    startup_lineage_matches(parent, agent, status)
        && lease_matches
        && startup_receipt_matches(receipt.0, receipt.1, receipt.2)
}

/// Rule — A cold child without runtime effects takes the class of its failed parent. One with effects is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(class =>
    ensures startup_failure_class_rule(route, no_runtime_effects, class),
))]
pub fn startup_failure_class(
    route: StartupFailureRoute,
    no_runtime_effects: bool,
) -> Result<Option<&'static str>, ()> {
    match route {
        StartupFailureRoute::Original => Ok(None),
        StartupFailureRoute::RequireNoRuntimeEffects { class } if no_runtime_effects => {
            Ok(Some(class))
        }
        StartupFailureRoute::RequireNoRuntimeEffects { .. } | StartupFailureRoute::Conflict => {
            Err(())
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DetachedHomeStep<H> {
    Install,
    Bind(H),
    Keep,
    Conflict,
}

/// Rule — A pending Home is bound only for the same request. A bound Home is kept only for the same receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    requires
        stored matches DetachedStoredHome::CheckRequest(home) ==> same_request.requires((&home, request)),
        stored matches DetachedStoredHome::CheckReceipt(home) ==> same_receipt.requires((&home, receipt)),
    ensures detached_home_step_rule(stored, request, receipt, same_request, same_receipt, step)
))]
pub fn detached_home_step<H, Q, P>(
    stored: DetachedStoredHome<H>,
    request: Q,
    receipt: P,
    same_request: impl FnOnce(&H, Q) -> bool,
    same_receipt: impl FnOnce(&H, P) -> bool,
) -> DetachedHomeStep<H> {
    match stored {
        DetachedStoredHome::Install => DetachedHomeStep::Install,
        DetachedStoredHome::CheckRequest(home) => {
            if same_request(&home, request) {
                DetachedHomeStep::Bind(home)
            } else {
                DetachedHomeStep::Conflict
            }
        }
        DetachedStoredHome::CheckReceipt(home) => {
            if same_receipt(&home, receipt) {
                DetachedHomeStep::Keep
            } else {
                DetachedHomeStep::Conflict
            }
        }
        DetachedStoredHome::Conflict => DetachedHomeStep::Conflict,
    }
}

/// Rule — Detached authority needs a cleanup of the same claim that lists the retained member.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    requires cleanup matches Some((claim, _)) ==> same_claim.requires((claim, origin)),
    ensures detached_cleanup_rule(cleanup, origin, retained, same_claim, admitted),
))]
pub fn detached_cleanup_admitted<C, O>(
    cleanup: Option<(C, &[(&str, &str)])>,
    origin: O,
    retained: (&str, &str),
    same_claim: impl FnOnce(C, O) -> bool,
) -> bool {
    let Some((claim, members)) = cleanup else {
        return false;
    };
    if !same_claim(claim, origin) {
        return false;
    }
    let mut at = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            cleanup == Some((claim, members)),
            same_claim.ensures((claim, origin), true),
            at <= members.len(),
            forall|i: int| 0 <= i < at ==> !same_cleanup_member(#[trigger] members@[i], retained),
        decreases members.len() - at,
    ))]
    while at < members.len() {
        if detached_cleanup_member_matches(members[at], retained) {
            return true;
        }
        at += 1;
    }
    false
}

/// Rule — A cleanup is recorded only on the native Home of the same request. Without a cleanup nothing changes.
#[cfg_attr(verus_keep_ghost, verus_spec(target =>
    requires cleanup matches Some(recorded) ==> native matches Some(pool) ==>
        same_request.requires((&recorded, &pool)),
    ensures home_cleanup_target_rule(cleanup, native, same_request, target),
))]
pub fn home_cleanup_target<C, N>(
    cleanup: Option<C>,
    native: Option<N>,
    same_request: impl FnOnce(&C, &N) -> bool,
) -> Result<Option<(N, C)>, ()> {
    match (cleanup, native) {
        (None, _) => Ok(None),
        (Some(cleanup), Some(native)) => {
            if same_request(&cleanup, &native) {
                Ok(Some((native, cleanup)))
            } else {
                Err(())
            }
        }
        (Some(_), None) => Err(()),
    }
}

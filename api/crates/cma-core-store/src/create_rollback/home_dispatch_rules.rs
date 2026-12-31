//! Decide who may send the one Home request of a Create and who may only read its answer.

use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("home_dispatch_rules_spec.rs");

/// What the caller may do with the Home request of its Create.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeDispatch<A> {
    First,
    Observe,
    Accepted(A),
}

/// Rule — A Home request belongs to this Create only when it names the same Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(own => ensures home_request_owner_rule(requested, sandbox, own)))]
pub fn home_request_is_own(requested: &str, sandbox: &str) -> bool {
    requested == sandbox
}

/// Rule — Only an executing Create may send, and only before its deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(window => ensures home_send_window_rule(phase, window)))]
pub fn home_send_window(phase: OpExecPhase) -> Option<&'static str> {
    match phase {
        OpExecPhase::Executing => Some("$lt"),
        OpExecPhase::FencingRollback => None,
    }
}

/// Rule — The request of a cold Create counts as unanswered from its deadline on. A native volume has no such request.
#[cfg_attr(verus_keep_ghost, verus_spec(window => ensures home_expiry_window_rule(kind, native_volume, window)))]
pub fn home_expiry_window(kind: MajorOpKind, native_volume: bool) -> Option<&'static str> {
    match kind {
        MajorOpKind::ProvisionSandbox if !native_volume => Some("$gte"),
        _ => None,
    }
}

/// The attachments of a stored Home.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HomeAttachments {
    pub released: bool,
    pub has_receipt: bool,
    pub has_native_pool: bool,
    pub native_volume: bool,
}

/// Rule — A Home still waits for the answer to its request when nothing is bound and nothing is released.
#[cfg_attr(verus_keep_ghost, verus_spec(unbound => ensures home_unbound_rule(home, unbound)))]
pub fn home_is_unbound(home: HomeAttachments) -> bool {
    !home.released && !home.has_receipt && !home.has_native_pool && !home.native_volume
}

/// Rule — Without a recorded origin nothing is known, and the stored Home is not read. A bound or released Home has no unanswered request.
#[cfg_attr(verus_keep_ghost, verus_spec(home =>
    requires one_home_read(origin, read_home),
    ensures unanswered_home_rule(origin, read_home, home)
))]
pub fn unanswered_home<O, H, E>(
    origin: Option<O>,
    read_home: impl FnOnce() -> Result<(HomeAttachments, H), E>,
) -> Result<Option<H>, E> {
    if origin.is_none() {
        return Ok(None);
    }
    match read_home() {
        Ok((attachments, home)) => {
            if home_is_unbound(attachments) {
                Ok(Some(home))
            } else {
                Ok(None)
            }
        }
        Err(error) => Err(error),
    }
}

/// Rule — The original sender is known only when the stored dispatch and the stored origin are both the single request.
#[cfg_attr(verus_keep_ghost, verus_spec(retained =>
    requires one_original_sender(dispatch, origin, single, same),
    ensures original_send_rule(dispatch, origin, single, same, retained)
))]
pub fn original_send_retained<D: Copy>(
    dispatch: Option<D>,
    origin: Option<D>,
    single: D,
    same: impl Fn(D, D) -> bool,
) -> bool {
    match (dispatch, origin) {
        (Some(dispatch), Some(origin)) => same(dispatch, single) && same(origin, single),
        _ => false,
    }
}

/// The stored dispatch marker of one Home request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeMarker {
    Foreign,
    /// The historical form without the tag of a single request.
    Plain,
    Single,
}

/// Rule — A stored marker is the plain form of the request, its single form, or foreign.
#[cfg_attr(verus_keep_ghost, verus_spec(marker =>
    requires one_marker_form(observed, plain, single, same),
    ensures home_marker_rule(observed, plain, single, same, marker)
))]
pub fn home_marker<D: Copy>(
    observed: Option<D>,
    plain: D,
    single: D,
    same: impl Fn(D, D) -> bool,
) -> HomeMarker {
    let Some(observed) = observed else {
        return HomeMarker::Foreign;
    };
    if same(observed, plain) {
        HomeMarker::Plain
    } else if same(observed, single) {
        HomeMarker::Single
    } else {
        HomeMarker::Foreign
    }
}

/// Rule — Both historical forms prove that this request was sent.
#[cfg_attr(verus_keep_ghost, verus_spec(sent => ensures home_marker_sent_rule(marker, sent)))]
pub fn home_marker_is_sent(marker: HomeMarker) -> bool {
    match marker {
        HomeMarker::Plain | HomeMarker::Single => true,
        HomeMarker::Foreign => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeReplayStep<A> {
    Observe,
    ReadAnswer(A),
    Refuse,
}

/// Rule — A later caller never sends. It observes, or it reads the recorded answer.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures home_replay_rule(marker, answer, step)))]
pub fn home_replay_step<A>(marker: HomeMarker, answer: Option<A>) -> HomeReplayStep<A> {
    if !home_marker_is_sent(marker) {
        return HomeReplayStep::Refuse;
    }
    match answer {
        Some(answer) => HomeReplayStep::ReadAnswer(answer),
        None => HomeReplayStep::Observe,
    }
}

/// The answer of the provider to one Home request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct HomeAnswer<'a, R, S> {
    /// The provider's own validation of the complete answer.
    pub is_valid: bool,
    pub operation_id: &'a str,
    pub request: R,
    pub has_native_authority: bool,
    pub provider_scope: S,
}

/// The Home request that this Create sent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct SentHomeRequest<'a, R, S> {
    pub operation_id: &'a str,
    pub request: R,
    pub scope: Option<S>,
}

/// Rule — A valid answer belongs to the same operation, the same request and the same provider scope. It holds no native authority.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    requires
        home_answer_is_compared(answer, sent) ==>
            same_request.requires((answer.request, sent.request)) && one_comparison(same_request, answer.request, sent.request),
        home_answer_is_compared(answer, sent) && same_request.ensures((answer.request, sent.request), true) ==>
            same_scope.requires((sent.scope->0, answer.provider_scope)) && one_comparison(same_scope, sent.scope->0, answer.provider_scope),
    ensures home_answer_match_rule(answer, sent, same_request, same_scope, matches)
))]
pub fn home_answer_matches<R, S>(
    answer: HomeAnswer<'_, R, S>,
    sent: SentHomeRequest<'_, R, S>,
    same_request: impl FnOnce(R, R) -> bool,
    same_scope: impl FnOnce(S, S) -> bool,
) -> bool {
    let Some(scope) = sent.scope else {
        return false;
    };
    answer.is_valid
        && !answer.has_native_authority
        && answer.operation_id == sent.operation_id
        && same_request(answer.request, sent.request)
        && same_scope(scope, answer.provider_scope)
}

/// What binds an answer to this Create.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub enum HomeAnswerCustody<'a> {
    /// A later caller reads the answer beside the stored marker.
    Recorded(HomeMarker),
    /// The sender returns with the answer to its own request.
    Returned {
        requested_sandbox: &'a str,
        sandbox: &'a str,
    },
}

/// Rule — A recorded answer needs the marker of a single request. A returned answer needs the same Sandbox. Both need the exact original request.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    requires
        home_answer_custody_holds(custody) && home_answer_is_compared(answer, sent) ==>
            same_request.requires((answer.request, sent.request)) && one_comparison(same_request, answer.request, sent.request),
        home_answer_custody_holds(custody) && home_answer_is_compared(answer, sent)
            && same_request.ensures((answer.request, sent.request), true) ==>
            same_scope.requires((sent.scope->0, answer.provider_scope)) && one_comparison(same_scope, sent.scope->0, answer.provider_scope),
    ensures home_answer_rule(custody, answer, sent, same_request, same_scope, accepted)
))]
pub fn home_answer_accepted<R, S>(
    custody: HomeAnswerCustody<'_>,
    answer: HomeAnswer<'_, R, S>,
    sent: SentHomeRequest<'_, R, S>,
    same_request: impl FnOnce(R, R) -> bool,
    same_scope: impl FnOnce(S, S) -> bool,
) -> bool {
    let held = match custody {
        HomeAnswerCustody::Recorded(marker) => matches!(marker, HomeMarker::Single),
        HomeAnswerCustody::Returned {
            requested_sandbox,
            sandbox,
        } => home_request_is_own(requested_sandbox, sandbox),
    };
    held && home_answer_matches(answer, sent, same_request, same_scope)
}

/// How the row of a parent that no longer executes the Create compares its fences with the one that sent the request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LateAnswerPlan {
    /// The fence that sent the request. Both parents compare their admitted or current fence with it.
    pub origin: i64,
    /// Compares the fence of the failed terminal with the current one.
    pub failed_terminal: &'static str,
    pub failed: &'static str,
    pub retiring: &'static str,
}

/// Rule — A failed parent ended under its current fence and still holds the fence that sent the request. A retiring parent holds a later one.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures late_answer_plan_rule(origin, plan)))]
pub fn late_answer_plan(origin: i64) -> LateAnswerPlan {
    LateAnswerPlan {
        origin,
        failed_terminal: "$eq",
        failed: "$eq",
        retiring: "$gt",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeAnswerWrite {
    Applied,
    /// The same custody holds another answer.
    Conflict,
    Superseded,
}

/// Rule — A refused answer conflicts while its custody still exists. Without that custody it is superseded.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures home_answer_write_rule(written, custody_exists, outcome)))]
pub fn home_answer_write(written: bool, custody_exists: bool) -> HomeAnswerWrite {
    if written {
        HomeAnswerWrite::Applied
    } else if custody_exists {
        HomeAnswerWrite::Conflict
    } else {
        HomeAnswerWrite::Superseded
    }
}

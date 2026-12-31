//! Decide who may send the one Home request of a Create and who may only read its answer.

use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("home_dispatch_rules_spec.rs");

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

/// Rule — The original sender is known only when both stored markers are the single request.
#[cfg_attr(verus_keep_ghost, verus_spec(retained => ensures original_send_rule(dispatch_matches, origin_matches, retained)))]
pub fn original_send_retained(dispatch_matches: bool, origin_matches: bool) -> bool {
    dispatch_matches && origin_matches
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeReplayStep {
    Observe,
    ReadAnswer,
    Refuse,
}

/// Rule — A later caller never sends. It observes, or it reads the recorded answer.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures home_replay_rule(marker, answered, step)))]
pub fn home_replay_step(marker: HomeMarker, answered: bool) -> HomeReplayStep {
    match marker {
        HomeMarker::Foreign => HomeReplayStep::Refuse,
        HomeMarker::Plain | HomeMarker::Single => {
            if answered {
                HomeReplayStep::ReadAnswer
            } else {
                HomeReplayStep::Observe
            }
        }
    }
}

/// Rule — An answer needs the custody that sent the request and the exact original request.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures home_answer_rule(custody_matches, original_matches, accepted)))]
pub fn home_answer_accepted(custody_matches: bool, original_matches: bool) -> bool {
    custody_matches && original_matches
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

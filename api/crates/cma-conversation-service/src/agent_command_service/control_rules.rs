//! What a control of a running response needs before the store is asked.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("control_rules_spec.rs");

use super::admission_rules::{StoreEnd, Work};
use super::caller_rules::{send_now_credential, Credential};
use crate::agent_command_worker::waiting_rules::WorkState;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Support {
    pub cancel: bool,
    pub steer: bool,
    pub resolve_approval: bool,
}

// Rule — A runtime without a conversation supports no control. Answers need nothing more, a Stop and a steering need their own capability.
#[cfg_attr(verus_keep_ghost, verus_spec(support => ensures runtime_support_rule(conversation, interrupt, steer, support)))]
pub fn runtime_support(conversation: bool, interrupt: bool, steer: bool) -> Support {
    Support {
        cancel: conversation && interrupt,
        steer: conversation && steer,
        resolve_approval: conversation,
    }
}

// Rule — A message is never a control.
#[cfg_attr(verus_keep_ghost, verus_spec(supported => ensures supported_control_rule(support, work, supported)))]
pub fn supported_control(support: Support, work: Work) -> bool {
    match work {
        Work::Interrupt => support.cancel,
        Work::Steer => support.steer,
        Work::Answer(_) => support.resolve_approval,
        Work::Message => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Inspection {
    /// Another Agent revision than the observed one.
    Stale,
    /// The store can decide at once.
    Skip,
    Ask,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct Control {
    pub work: Work,
    pub supported: bool,
    /// A first attempt has met a conflict.
    pub recovering: bool,
    pub expected_revision: u64,
    pub observed_revision: u64,
    pub target_turn: u64,
}

// Rule — Only the first attempt of a supported Stop goes to the store without an inspection, while its target is the running turn of a revision that has not gone back.
#[cfg_attr(verus_keep_ghost, verus_spec(inspection => ensures control_inspection_rule(control, revision, active_turn, inspection)))]
pub fn control_inspection(control: Control, revision: u64, active_turn: Option<u64>) -> Inspection {
    if revision != control.observed_revision {
        return Inspection::Stale;
    }
    let running = match active_turn {
        Some(turn) => turn == control.target_turn,
        None => false,
    };
    if matches!(control.work, Work::Interrupt)
        && control.supported
        && !control.recovering
        && revision >= control.expected_revision
        && running
    {
        Inspection::Skip
    } else {
        Inspection::Ask
    }
}

// Rule — Only a Stop that met a conflict is observed again, and only while its retry time lasts. The time is what is left in nanoseconds.
#[cfg_attr(verus_keep_ghost, verus_spec(again => ensures observes_stop_again_rule(end, work, left, again)))]
pub fn observes_stop_again(end: StoreEnd, work: Work, left: Option<u128>) -> bool {
    let in_time = match left {
        Some(left) => left != 0,
        None => false,
    };
    matches!(end, StoreEnd::Conflict) && matches!(work, Work::Interrupt) && in_time
}

// Rule — A second observation counts only when the Agent moved on from the expected revision, did not go back from the first one and came in time.
#[cfg_attr(verus_keep_ghost, verus_spec(newer => ensures newer_observation_rule(revision, expected, observed, left, newer)))]
pub fn newer_observation(revision: u64, expected: u64, observed: u64, left: u128) -> bool {
    revision > expected && revision >= observed && left != 0
}

// Rule — A queued message cannot replace its own response.
#[cfg_attr(verus_keep_ghost, verus_spec(other => ensures another_response_rule(queued, running, other)))]
pub fn another_response(queued: &str, running: &str) -> bool {
    queued != running
}

// Rule — A response is active while it has not ended and its turn is the running turn of the Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(active => ensures active_target_rule(state, turn, active_turn, active)))]
pub fn active_target(state: WorkState, turn: Option<u64>, active_turn: Option<u64>) -> bool {
    let running = match (turn, active_turn) {
        (Some(turn), Some(active)) => turn == active,
        _ => false,
    };
    running && !matches!(state, WorkState::Ended)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct SendNow {
    pub target_active: bool,
    pub may_cancel: bool,
    pub credential: Credential,
    pub store_supports: bool,
    pub needs_money: bool,
    pub may_operate: bool,
    pub may_interact: bool,
}

// Rule — The queued interruption is shown only for an active response with both permissions, an own credential and a store and a runtime that carry it, and never for funded work.
#[cfg_attr(verus_keep_ghost, verus_spec(offered => ensures offers_send_now_rule(view, offered)))]
pub fn offers_send_now(view: SendNow) -> bool {
    view.target_active
        && view.may_cancel
        && send_now_credential(view.credential)
        && view.store_supports
        && !view.needs_money
        && view.may_operate
        && view.may_interact
}

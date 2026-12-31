//! Receiver admission, confirmation and durable ownership decisions.

use crate::observed_owner::{same_owner, ObservedOwner, OwnerIdentity};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("manager_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_GATES: usize = 4_096;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_CHALLENGES: usize = 16;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManagerScope<'a> {
    Agent(&'a str),
    Sandbox(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ManagerRecordPath<'a> {
    HashAgent(&'a str),
    Literal(&'static str),
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(path => ensures manager_record_path_rule(scope, path)))]
pub fn manager_record_path(scope: ManagerScope<'_>) -> ManagerRecordPath<'_> {
    match scope {
        ManagerScope::Agent(agent) => {
            let bytes = agent.as_bytes();
            if !bytes.is_empty() && bytes.len() <= 128 {
                ManagerRecordPath::HashAgent(agent)
            } else {
                ManagerRecordPath::Refuse
            }
        }
        ManagerScope::Sandbox(_) => ManagerRecordPath::Literal("sandbox.json"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(full => ensures manager_gate_full_rule(resident, full)))]
pub fn manager_gate_full(resident: usize) -> bool {
    resident >= MAX_GATES
}

#[cfg_attr(verus_keep_ghost, verus_spec(inspect => ensures manager_inspect_gate_rule(handles, inspect)))]
pub fn manager_inspect_gate(handles: usize) -> bool {
    handles <= 1
}

#[cfg_attr(verus_keep_ghost, verus_spec(allow => ensures manager_challenge_limit_rule(pending, allow)))]
pub fn manager_challenge_limit(pending: usize) -> bool {
    pending < MAX_CHALLENGES
}

#[cfg_attr(verus_keep_ghost, verus_spec(live => ensures manager_live_deadline_rule(remaining, live)))]
pub fn manager_live_deadline(remaining: Option<u128>) -> bool {
    matches!(remaining, Some(nanos) if nanos > 0)
}

#[cfg_attr(verus_keep_ghost, verus_spec(refresh => ensures manager_refresh_rule(current, wanted, required, retired, deadline_retained, refresh)))]
pub fn manager_refresh(
    current: Option<ObservedOwner<'_>>,
    wanted: ObservedOwner<'_>,
    required: bool,
    retired: bool,
    deadline_retained: bool,
) -> bool {
    match current {
        Some(current) => same_owner(current, wanted) && required && !retired && deadline_retained,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ManagerChallenge {
    ReadClock,
    Confirm,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures manager_challenge_rule(observed, wanted, time, action)))]
pub fn manager_challenge(
    observed: ObservedOwner<'_>,
    wanted: ObservedOwner<'_>,
    time: Option<Option<u128>>,
) -> ManagerChallenge {
    if !same_owner(observed, wanted) {
        return ManagerChallenge::Refuse;
    }
    match time {
        None => ManagerChallenge::ReadClock,
        Some(remaining) if manager_live_deadline(remaining) => ManagerChallenge::Confirm,
        Some(_) => ManagerChallenge::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(revision => ensures manager_confirm_revision_rule(before, current, wanted, required, revision)))]
pub fn manager_confirm_revision(
    before: u64,
    current: Option<ObservedOwner<'_>>,
    wanted: ObservedOwner<'_>,
    required: bool,
) -> Option<u64> {
    match current {
        Some(current) if same_owner(current, wanted) && required => Some(before),
        _ => before.checked_add(1),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct ManagerRecord<T> {
    pub owner: T,
    pub required: bool,
    pub retired: bool,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(record => ensures manager_confirm_record_rule(owner, revision, record)))]
pub fn manager_confirm_record<T>(owner: T, revision: u64) -> ManagerRecord<T> {
    ManagerRecord {
        owner,
        required: true,
        retired: false,
        revision,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(record => ensures manager_revoke_record_rule(owner, before, record)))]
pub fn manager_revoke_record<T>(owner: T, before: u64) -> Option<ManagerRecord<T>> {
    match before.checked_add(1) {
        Some(revision) => Some(ManagerRecord {
            owner,
            required: true,
            retired: true,
            revision,
        }),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(save => ensures manager_persist_confirmation_rule(refresh, save)))]
pub fn manager_persist_confirmation(refresh: bool) -> bool {
    !refresh
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ManagerPublicationEffect<T> {
    RetainRecord(T),
    ClearDeadline,
    ClearChallenges,
    Notify,
}

#[cfg_attr(verus_keep_ghost, verus_spec(actions => ensures manager_publish_failure_rule(next, observed, actions)))]
pub fn manager_publish_failure<T, E>(
    next: T,
    observed: Result<(), E>,
) -> Result<(), (E, [ManagerPublicationEffect<T>; 4])> {
    match observed {
        Ok(()) => Ok(()),
        Err(error) => Err((
            error,
            [
                ManagerPublicationEffect::RetainRecord(next),
                ManagerPublicationEffect::ClearDeadline,
                ManagerPublicationEffect::ClearChallenges,
                ManagerPublicationEffect::Notify,
            ],
        )),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ManagerWatermarkInput<T> {
    Empty,
    Agent,
    Sandbox(T),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ManagerWatermark<T> {
    Absent,
    Present(T, bool),
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(watermark => ensures manager_watermark_rule(owner, retired, watermark)))]
pub fn manager_watermark<T>(owner: ManagerWatermarkInput<T>, retired: bool) -> ManagerWatermark<T> {
    match owner {
        ManagerWatermarkInput::Empty => ManagerWatermark::Absent,
        ManagerWatermarkInput::Agent => ManagerWatermark::Refuse,
        ManagerWatermarkInput::Sandbox(owner) => ManagerWatermark::Present(owner, retired),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allow => ensures manager_session_agent_rule(requested, token, allow)))]
pub fn manager_session_agent(requested: &str, token: Option<&str>) -> bool {
    match token {
        None => true,
        Some(agent) => agent == requested,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches_scope => ensures manager_scope_rule(scope, owner, matches_scope)))]
pub fn manager_scope(scope: ManagerScope<'_>, owner: ObservedOwner<'_>) -> bool {
    match (scope, owner.identity) {
        (ManagerScope::Agent(id), OwnerIdentity::Agent { agent }) => agent == id,
        (ManagerScope::Sandbox(id), OwnerIdentity::Sandbox { sandbox, .. }) => sandbox == id,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ManagerDeadline {
    Prior,
    Challenge,
}

#[cfg_attr(verus_keep_ghost, verus_spec(deadline => ensures manager_deadline_source_rule(refresh, prior, deadline)))]
pub fn manager_deadline_source(refresh: bool, prior: Option<u128>) -> ManagerDeadline {
    if refresh && matches!(prior, Some(delta) if delta > 0) {
        ManagerDeadline::Prior
    } else {
        ManagerDeadline::Challenge
    }
}

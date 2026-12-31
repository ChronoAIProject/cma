//! Evidence for an explicitly authorized pause at the current log head.

use crate::status::{AgentStatus, SandboxStatus};
use crate::store::SandboxStoreError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("consented_pause_spec.rs");

/// The timestamp is checked before ownership, including when both are invalid.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures consent_request_rule(time, stored, owner, result)))]
pub fn check_consent_request(
    time: Option<u64>,
    stored: &str,
    owner: &str,
) -> Result<u64, SandboxStoreError> {
    let time = time.ok_or(SandboxStoreError::InvalidTransaction(
        "consented pause time is invalid",
    ))?;
    if stored != owner {
        return Err(SandboxStoreError::InvalidTransaction(
            "consented pause owner differs",
        ));
    }
    Ok(time)
}

/// An explicitly approved pause requires a nonempty roster in an Active Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures consent_header_rule(status, agents, result)))]
pub fn consent_header(status: SandboxStatus, agents: usize) -> bool {
    matches!(status, SandboxStatus::Active) && agents != 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ConsentLog<'a> {
    pub agent: &'a str,
    pub sequence: u64,
    pub appended: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ConsentActivity<'a> {
    pub agent: &'a str,
    pub status: AgentStatus,
    pub active_turn: Option<u64>,
    pub work_pending: bool,
    pub stop_requested: bool,
    pub queued: bool,
    pub conversation: Option<&'a str>,
    pub generation: Option<u64>,
    pub sequence: u64,
    pub log: Option<ConsentLog<'a>>,
}

/// Every live Agent must be idle and have an exact, present, nonfuture log head.
#[allow(clippy::needless_as_bytes, reason = "Specify the conversation ID limit in bytes")]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures consent_activity_rule(activity, now, result)))]
pub fn consent_activity(activity: &ConsentActivity<'_>, now: u64) -> bool {
    if !matches!(activity.status, AgentStatus::Ready | AgentStatus::Paused)
        || activity.active_turn.is_some()
        || activity.work_pending
        || activity.stop_requested
        || activity.queued
    {
        return false;
    }
    let Some(conversation) = activity.conversation else {
        return false;
    };
    if conversation.is_empty()
        || conversation.as_bytes().len() > 512
        || !matches!(activity.generation, Some(generation) if generation > 0)
        || activity.sequence == 0
    {
        return false;
    }
    let Some(log) = &activity.log else {
        return false;
    };
    log.agent == activity.agent
        && log.sequence == activity.sequence
        && matches!(log.appended, Some(at) if at <= now)
}

//! Active session admission and its ordered MongoDB count plan.

use crate::admission::{AdmissionCause, AdmissionCeilings};
use cma_sandbox_domain::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("admission_session_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SessionAdmission<'a> {
    Allow,
    Refuse,
    Check {
        ceilings: &'a AdmissionCeilings,
        read_public_cohort: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures
    session_admission_rule(active_turn, status, settings, cause, existing_consumer, plan)
))]
pub fn session_admission<'a>(
    active_turn: bool,
    status: AgentStatus,
    settings: &'a Result<AdmissionCeilings, ()>,
    cause: AdmissionCause,
    existing_consumer: bool,
) -> SessionAdmission<'a> {
    if active_turn || matches!(status, AgentStatus::Working | AgentStatus::WaitingApproval) {
        return SessionAdmission::Allow;
    }
    match settings {
        Err(()) if matches!(cause, AdmissionCause::Continuation) => SessionAdmission::Allow,
        Err(()) => SessionAdmission::Refuse,
        Ok(ceilings)
            if ceilings.active_sessions.is_none() && ceilings.owner_active_sessions.is_none() =>
        {
            SessionAdmission::Allow
        }
        Ok(ceilings) => SessionAdmission::Check {
            ceilings,
            read_public_cohort: ceilings.active_sessions.is_some()
                && ceilings.existing_reserve.active_sessions.unwrap_or(0) > 0
                && !existing_consumer,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SessionCount<'a> {
    Skip,
    Refuse,
    Query {
        owner: Option<&'a str>,
        index: &'static str,
        limit: u32,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures session_count_step_rule(limit, owner, step)))]
pub fn session_count_step(limit: Option<u32>, owner: Option<&str>) -> SessionCount<'_> {
    match limit {
        None => SessionCount::Skip,
        Some(0) => SessionCount::Refuse,
        Some(limit) => SessionCount::Query {
            owner,
            index: if owner.is_some() {
                "agents_owner_status_updated"
            } else {
                "agents_live_connections"
            },
            limit,
        },
    }
}

/// The global count or refusal always precedes the owner check.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures
    session_count_plan_rule(ceilings, owner, public_cohort, plan@)
))]
pub fn session_count_plan<'a>(
    ceilings: &AdmissionCeilings,
    owner: &'a str,
    public_cohort: bool,
) -> [SessionCount<'a>; 2] {
    let global = match ceilings.active_sessions {
        Some(limit) if public_cohort => {
            Some(limit.saturating_sub(ceilings.existing_reserve.active_sessions.unwrap_or(0)))
        }
        limit => limit,
    };
    [
        session_count_step(global, None),
        session_count_step(ceilings.owner_active_sessions, Some(owner)),
    ]
}

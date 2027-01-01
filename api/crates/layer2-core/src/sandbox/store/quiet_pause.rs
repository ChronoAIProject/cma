//! Owner-consented quiescence is independent of automatic inactivity policy.

use std::collections::BTreeSet;

use cma_sandbox_domain::store::consented_pause::{
    check_consent_request, consent_activity, consent_header, ConsentActivity, ConsentLog,
};
use cma_sandbox_domain::store::store_parent_matches;

use crate::sandbox::lifecycle::ActiveOpLease;
use crate::sandbox::{Sandbox, SandboxAgentActivity, SandboxEventKind, SandboxStatus};
use crate::{seconds_from_rfc3339, SubjectId};

use super::{SandboxMaintenanceApplication, SandboxMaintenanceOutcome, SandboxStoreError};

/// Decide an explicitly approved pause from a complete, transactionally fenced
/// Agent activity projection. The store must atomically bind this result to its
/// still-approved workflow record and fence every live Agent before persisting.
/// An owner approval does not authorize interrupting an active or queued turn.
#[doc(hidden)]
pub fn apply_consented_quiet_pause(
    current: &Sandbox,
    live_agents: &[SandboxAgentActivity],
    owner: &SubjectId,
    requested_at: &str,
    issue_lease: impl FnOnce() -> Result<ActiveOpLease, SandboxStoreError>,
) -> Result<SandboxMaintenanceApplication, SandboxStoreError> {
    let now = check_consent_request(
        seconds_from_rfc3339(requested_at),
        current.owner.as_str(),
        owner.as_str(),
    )?;
    current
        .validate()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let ineligible =
        || SandboxMaintenanceApplication::Complete(SandboxMaintenanceOutcome::NotEligible);
    if !consent_header(current.status, live_agents.len()) {
        return Ok(ineligible());
    }
    let mut seen = BTreeSet::new();
    if live_agents.iter().any(|activity| {
        !store_parent_matches(activity.sandbox_id.as_str(), current.id.as_str())
            || !seen.insert(&activity.agent_id)
            || !consent_activity(
                &ConsentActivity {
                    agent: activity.agent_id.as_str(),
                    status: activity.status,
                    active_turn: activity.active_turn,
                    work_pending: activity.work_pending,
                    stop_requested: activity.stop_requested,
                    queued: activity.queued_messages_present,
                    conversation: activity.conversation_id.as_deref(),
                    generation: activity.runtime_generation,
                    sequence: activity.last_seq,
                    log: activity.newest_log.as_ref().map(|log| ConsentLog {
                        agent: log.agent_id.as_str(),
                        sequence: log.seq,
                        appended: seconds_from_rfc3339(&log.appended_at),
                    }),
                },
                now,
            )
    }) {
        return Ok(ineligible());
    }
    let mut sandbox = current.clone();
    if sandbox
        .begin_pause(
            requested_at.to_owned(),
            Some("Applying your approved service access update.".into()),
            issue_lease()?,
        )
        .is_err()
    {
        return Ok(ineligible());
    }
    sandbox
        .validate()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok(SandboxMaintenanceApplication::Persist {
        expected_revision: current.revision,
        sandbox: Box::new(sandbox),
        event: SandboxEventKind::StatusChanged {
            from: SandboxStatus::Active,
            to: SandboxStatus::Pausing,
        },
    })
}

#[cfg(test)]
#[path = "quiet_pause_tests.rs"]
mod tests;

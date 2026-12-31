use std::collections::BTreeMap;

use crate::agent_log_event::{AgentLogEvent, AgentLogRecord};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pending_approvals_spec.rs");

/// Pending requests reconstructed from an ordered, committed Agent log.
/// Each approval identity keeps the latest entry that names it since the last reset.
#[derive(Clone)]
pub struct PendingAgentApprovals<E>(BTreeMap<String, E>);

impl<E> Default for PendingAgentApprovals<E> {
    // formal: core — Start from the empty map. | pending_approvals::no_pending_approvals
    fn default() -> Self {
        Self(no_pending_approvals())
    }
}

impl<E: AgentLogRecord + Clone> PendingAgentApprovals<E> {
    // formal: core — Keep the entry under the decided identity, or drop every kept entry on a reset. | pending_approvals::pending_approval_change
    pub fn observe(&mut self, entry: &E) {
        match pending_approval_change(entry.event()) {
            PendingApprovalChange::Request(approval_id)
            | PendingApprovalChange::Resolve(approval_id) => {
                self.0.insert(approval_id.to_owned(), entry.clone());
            }
            PendingApprovalChange::Reset => self.0.clear(),
            PendingApprovalChange::Keep => {}
        }
    }

    /// A validated suffix is sufficient only if it contains a state reset.
    /// Without that boundary, requests from earlier history may still be pending.
    // formal: core — Replay the suffix from the last entry that resets pending requests. | pending_approvals::pending_approval_change
    pub fn from_reset_suffix(entries: &[E]) -> Option<Vec<E>> {
        let boundary = entries.iter().rposition(|entry| {
            matches!(
                pending_approval_change(entry.event()),
                PendingApprovalChange::Reset
            )
        })?;
        let mut pending = Self::default();
        for entry in &entries[boundary..] {
            pending.observe(entry);
        }
        Some(pending.into_entries())
    }

    /// The requests still waiting, in the order of their identities.
    // formal: core — Return the identities whose latest entry is a request. | pending_approvals::pending_approval_change
    pub fn into_entries(self) -> Vec<E> {
        let mut waiting = Vec::new();
        for entry in self.0.into_values() {
            let change = pending_approval_change(entry.event());
            if matches!(change, PendingApprovalChange::Request(_)) {
                waiting.push(entry);
            }
        }
        waiting
    }
}

// Rule — A new replay knows no approval.
#[cfg_attr(verus_keep_ghost, verus_spec(kept => ensures no_pending_approvals_rule(kept@)))]
pub fn no_pending_approvals<E>() -> BTreeMap<String, E> {
    BTreeMap::new()
}

/// How one log entry changes the pending requests.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingApprovalChange<'a> {
    Request(&'a str),
    Resolve(&'a str),
    Reset,
    Keep,
}

// Rule — A request waits until it is resolved under its own identity. A turn boundary, stop or deletion ends every waiting request.
#[cfg_attr(verus_keep_ghost, verus_spec(change => ensures pending_approval_change_rule(event, change)))]
pub fn pending_approval_change(event: AgentLogEvent<'_>) -> PendingApprovalChange<'_> {
    match event {
        AgentLogEvent::ApprovalRequested { approval_id } => {
            PendingApprovalChange::Request(approval_id)
        }
        AgentLogEvent::ApprovalResolved { approval_id } => {
            PendingApprovalChange::Resolve(approval_id)
        }
        AgentLogEvent::TurnStarted { .. }
        | AgentLogEvent::TurnCompleted { .. }
        | AgentLogEvent::TurnFailed { .. }
        | AgentLogEvent::TurnInterrupted { .. }
        | AgentLogEvent::Stopped
        | AgentLogEvent::Deleted => PendingApprovalChange::Reset,
        AgentLogEvent::OwnerMessage
        | AgentLogEvent::AgentMessage
        | AgentLogEvent::ToolCallStarted
        | AgentLogEvent::ToolCallUpdated
        | AgentLogEvent::ToolOutputReported
        | AgentLogEvent::ConversationGap
        | AgentLogEvent::Other => PendingApprovalChange::Keep,
    }
}

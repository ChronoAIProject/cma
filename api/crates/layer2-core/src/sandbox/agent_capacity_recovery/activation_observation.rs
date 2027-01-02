//! Read the original fields used by the capacity activation comparison.

use crate::profiles::AgentProfileSnapshot;
use crate::sandbox::turn_timeout::TurnTimeout;
use crate::sandbox::{
    Agent, AgentObservations, AgentOperationRecord, AgentOrigin, AgentPreferences, AgentSettings,
    AgentStopReason, AgentWorkLease, AgentWorkState, ConversationState, FirstMessageRecord,
    QueuedAgentMessage, RuntimeBinding, TypedFailure,
};
use crate::RuntimeCapabilities;

use super::records::{
    ActivationAgent, ActivationRecord, ActivationTarget, ActivationWork,
    RecordedValue::{self, Count, OptionalCount, OptionalText, Text},
};
use super::{
    OriginalOpenReceipt, RecoveryActivation, RecoveryRequest, RecoveryTarget, RecoveryWork,
};

/// These nested records already have exact typed equality, including nonserialized work custody.
#[derive(PartialEq, Eq)]
pub(super) struct RetainedAgent<'a> {
    profile: &'a AgentProfileSnapshot,
    capabilities: &'a RuntimeCapabilities,
    work: &'a AgentWorkState,
    failure: &'a Option<TypedFailure>,
    requested_stop_reason: &'a Option<AgentStopReason>,
    stop_reason: &'a Option<AgentStopReason>,
    origin: &'a AgentOrigin,
    observations: &'a AgentObservations,
    settings: &'a Option<AgentSettings>,
    preferences: &'a AgentPreferences,
    first_message: &'a Option<FirstMessageRecord>,
    turn_timeout: &'a Option<TurnTimeout>,
    operation: &'a Option<AgentOperationRecord>,
    queued_messages: &'a [QueuedAgentMessage],
}

// formal: blocked — Compare every opaque retained Agent field on both original records. | Derived typed equality on original records | Keep the complete work, profile, capabilities, origin, and conversation payload. | sandbox::agent_capacity_recovery::tests::recovery_restart::current::completed_activation_allows_only_verified_output_progress
pub(super) fn same_retained_agent(left: &RetainedAgent<'_>, right: &RetainedAgent<'_>) -> bool {
    left == right
}

struct TargetObservation<'a> {
    fields: [RecordedValue<'a>; 13],
    open: &'a OriginalOpenReceipt,
}

impl<'a> TargetObservation<'a> {
    // formal: no decision — Carry all target and retained runtime fields in their original positions.
    fn from(target: &'a RecoveryTarget) -> Self {
        let RecoveryTarget {
            agent_id,
            creation_key,
            creation_fingerprint,
            conversation_id,
            conversation_generation,
            runtime:
                RuntimeBinding {
                    boot_id,
                    runtime_id,
                    runtime_version,
                    provision_generation,
                    bound_at,
                },
            home_identity,
            original_open,
            active_turn,
            input_sha256,
        } = target;
        Self {
            fields: [
                Text(agent_id.as_str()),
                Text(creation_key),
                Text(creation_fingerprint),
                Text(conversation_id),
                Count(*conversation_generation),
                OptionalText(boot_id.as_deref()),
                Text(runtime_id),
                Text(runtime_version),
                OptionalCount(*provision_generation),
                Text(bound_at),
                Text(home_identity),
                OptionalCount(*active_turn),
                Text(input_sha256),
            ],
            open: original_open,
        }
    }

    // formal: no decision — Borrow the original target fields and Open receipt.
    fn record(&self) -> ActivationTarget<'_, OriginalOpenReceipt> {
        ActivationTarget {
            fields: &self.fields,
            open: self.open,
        }
    }
}

struct WorkObservation<'a> {
    fields: [RecordedValue<'a>; 15],
    target: TargetObservation<'a>,
}

impl<'a> WorkObservation<'a> {
    // formal: no decision — Carry the complete completed work and optional lease as read.
    fn from(work: &'a RecoveryWork) -> Self {
        let RecoveryWork {
            format_version,
            request:
                RecoveryRequest {
                    agent_id,
                    creation_key,
                    creation_fingerprint,
                    failure_seq,
                    requested_at,
                },
            target,
            phase,
            revision,
            attempts,
            next_fence,
            lease,
            ready_at,
            completed_at,
        } = work;
        let held = lease.as_ref().map(
            |AgentWorkLease {
                 holder,
                 fence,
                 expires_at,
             }| { (holder.as_str(), *fence, expires_at.as_str()) },
        );
        Self {
            fields: [
                Count(u64::from(*format_version)),
                Text(agent_id.as_str()),
                Text(creation_key),
                Text(creation_fingerprint),
                Count(*failure_seq),
                Text(requested_at),
                Count(*phase as u64),
                Count(*revision),
                Count(u64::from(*attempts)),
                Count(*next_fence),
                OptionalText(held.map(|lease| lease.0)),
                OptionalCount(held.map(|lease| lease.1)),
                OptionalText(held.map(|lease| lease.2)),
                Text(ready_at),
                OptionalText(completed_at.as_deref()),
            ],
            target: TargetObservation::from(target),
        }
    }

    // formal: no decision — Borrow the complete completed work and its own target.
    fn record(&self) -> ActivationWork<'_, OriginalOpenReceipt> {
        ActivationWork {
            fields: &self.fields,
            target: self.target.record(),
        }
    }
}

struct AgentObservation<'a> {
    fields: [RecordedValue<'a>; 17],
    retained: RetainedAgent<'a>,
    fence: u64,
    revision: u64,
    seq: u64,
    updated_at: &'a str,
}

impl<'a> AgentObservation<'a> {
    // formal: no decision — Carry all Agent fields, with revision, sequence and update time available to the readback rule.
    fn from(agent: &'a Agent) -> Self {
        let Agent {
            id,
            worktree_id,
            workspace_id,
            sandbox_id,
            owner,
            creation_key,
            creation_fingerprint,
            profile,
            capabilities,
            status,
            conversation:
                ConversationState {
                    observations,
                    settings,
                    preferences,
                    managed_guidance_revision,
                    conversation_id,
                    runtime_generation,
                    last_seq,
                    first_message,
                    active_turn,
                    turn_timeout,
                    operation,
                    queued_messages,
                },
            work,
            failure,
            title,
            created_at,
            updated_at,
            ready_at,
            stopped_at,
            requested_stop_reason,
            stop_reason,
            deleted_at,
            origin,
            revision,
        } = agent;
        Self {
            fields: [
                Text(id.as_str()),
                Text(worktree_id.as_str()),
                Text(workspace_id.as_str()),
                Text(sandbox_id.as_str()),
                Text(owner.as_str()),
                Text(creation_key),
                Text(creation_fingerprint),
                Count(*status as u64),
                OptionalText(title.as_deref()),
                Text(created_at),
                OptionalText(ready_at.as_deref()),
                OptionalText(stopped_at.as_deref()),
                OptionalText(deleted_at.as_deref()),
                Count(*managed_guidance_revision),
                OptionalText(conversation_id.as_deref()),
                OptionalCount(*runtime_generation),
                OptionalCount(*active_turn),
            ],
            retained: RetainedAgent {
                profile,
                capabilities,
                work,
                failure,
                requested_stop_reason,
                stop_reason,
                origin,
                observations,
                settings,
                preferences,
                first_message,
                turn_timeout,
                operation,
                queued_messages,
            },
            fence: work.next_fence,
            revision: *revision,
            seq: *last_seq,
            updated_at,
        }
    }

    // formal: no decision — Borrow the Agent fields, stored fence and journal values.
    fn record(&self) -> ActivationAgent<'_, RetainedAgent<'a>> {
        ActivationAgent {
            fields: &self.fields,
            retained: &self.retained,
            fence: self.fence,
            revision: self.revision,
            seq: self.seq,
            updated_at: self.updated_at,
        }
    }
}

pub(super) struct ActivationObservation<'a> {
    completed: WorkObservation<'a>,
    target: TargetObservation<'a>,
    agent: AgentObservation<'a>,
}

impl<'a> ActivationObservation<'a> {
    // formal: no decision — Project the completed work, current target and Agent independently.
    pub(super) fn from(activation: &'a RecoveryActivation) -> Self {
        let RecoveryActivation {
            completed,
            agent,
            target,
        } = activation;
        Self {
            completed: WorkObservation::from(completed),
            target: TargetObservation::from(target),
            agent: AgentObservation::from(agent),
        }
    }

    // formal: no decision — Borrow the same three records for exact comparison.
    pub(super) fn record(&self) -> ActivationRecord<'_, OriginalOpenReceipt, RetainedAgent<'a>> {
        ActivationRecord {
            completed: self.completed.record(),
            target: self.target.record(),
            agent: self.agent.record(),
        }
    }
}

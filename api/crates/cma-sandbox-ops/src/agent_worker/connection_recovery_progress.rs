//! Revalidate the retained prompt before publishing a reconnected receiver.
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease, store::AgentConnectionRecoveryCandidate, Agent,
    AgentOperationDelivery, AgentOperationIntent, AgentOperationRecord, AgentSettings, AgentStatus,
    FirstMessageDelivery, FirstMessageRecord,
};

use super::settings_recovery::{same_settings_replay, SettingsDelivery, SettingsReplay};

// formal: blocked — The legacy Agent projection and eligibility read supply recovery_identity, same_settings_replay, turn_custody and first_dispatch | skill_cases::settings_recovery_refuses_a_changed_pending_operation
pub fn same_recovery_observation(observed: &Agent, current: &Agent) -> bool {
    let original = &observed.conversation;
    let latest = &current.conversation;
    crate::operation_rules::recovery_identity(
        recovery_identity(observed),
        recovery_identity(current),
        latest.settings == original.settings,
    ) && same_settings_replay(
        original.operation.as_ref().and_then(settings_replay),
        latest.operation.as_ref().and_then(settings_replay),
    ) && same_turn_custody(observed.operation_lease(), current.operation_lease())
        && (!(observed.settings_pending() || current.settings_pending())
            || latest.operation == original.operation)
        && same_first_dispatch(observed, current)
        && AgentConnectionRecoveryCandidate::from_agent(current)
            .is_some_and(|candidate| candidate.recovery_eligible)
}

// formal: blocked — Project the model, enum tags and optional prompt from the legacy settings record | skill_cases::settings_recovery_refuses_a_changed_pending_operation
fn setting_fields(settings: &AgentSettings) -> [Option<&str>; 4] {
    use layer2_core::profiles::{PermissionLevel, ThinkingEffort};

    let AgentSettings {
        model,
        reasoning_effort,
        permission_mode,
        system_prompt,
    } = settings;
    let effort = match reasoning_effort {
        ThinkingEffort::Minimal => "minimal",
        ThinkingEffort::Low => "low",
        ThinkingEffort::Medium => "medium",
        ThinkingEffort::High => "high",
        ThinkingEffort::XHigh => "xhigh",
    };
    let permission = match permission_mode {
        PermissionLevel::Guarded => "guarded",
        PermissionLevel::Autonomous => "autonomous",
    };
    [
        Some(model),
        Some(effort),
        Some(permission),
        system_prompt.as_deref(),
    ]
}

// formal: blocked — Project the complete legacy UpdateSettings record and its delivery tag into the replay rule | skill_cases::settings_recovery_refuses_a_changed_pending_operation
fn settings_replay(record: &AgentOperationRecord) -> Option<SettingsReplay<'_>> {
    let AgentOperationRecord {
        sequence,
        runtime_generation,
        turn_sequence,
        intent,
        state,
        dispatch_fenced_at,
        write_confirmed_at,
        execution_observed_at,
        failed_at,
        failure,
    } = record;
    let AgentOperationIntent::UpdateSettings { settings, previous } = intent else {
        return None;
    };
    let delivery = match state {
        AgentOperationDelivery::DispatchFenced => SettingsDelivery::DispatchFenced,
        AgentOperationDelivery::WriteConfirmed => SettingsDelivery::WriteConfirmed,
        AgentOperationDelivery::ExecutionObserved => SettingsDelivery::ExecutionObserved,
        AgentOperationDelivery::PreWriteFailed => SettingsDelivery::PreWriteFailed,
        AgentOperationDelivery::RecoveryRequired => SettingsDelivery::RecoveryRequired,
        AgentOperationDelivery::RuntimeLost => SettingsDelivery::RuntimeLost,
    };
    let [model, effort, permission, prompt] = setting_fields(settings);
    let [previous_model, previous_effort, previous_permission, previous_prompt] =
        previous.as_ref().map_or([None; 4], setting_fields);
    Some(SettingsReplay {
        delivery,
        sequence: *sequence,
        runtime_generation: *runtime_generation,
        turn_sequence: *turn_sequence,
        evidence: [
            Some(dispatch_fenced_at),
            write_confirmed_at.as_deref(),
            execution_observed_at.as_deref(),
            failed_at.as_deref(),
            failure.as_ref().map(|failure| failure.code.as_str()),
            failure.as_ref().map(|failure| failure.detail.as_str()),
            failure.as_ref().map(|failure| failure.occurred_at.as_str()),
            model,
            effort,
            permission,
            prompt,
            previous_model,
            previous_effort,
            previous_permission,
            previous_prompt,
        ],
    })
}

// formal: blocked — Project the precise legacy Agent birth, owner, revision and conversation fields | funding_reconciliation::worker_and_reconciliation_rules_preserve_refusal_precedence
fn recovery_identity(agent: &Agent) -> crate::operation_rules::RecoveryIdentity<'_> {
    crate::operation_rules::RecoveryIdentity {
        agent: agent.id.as_str(),
        owner: agent.owner.as_str(),
        created_at: &agent.created_at,
        revision: agent.revision,
        last_seq: agent.conversation.last_seq,
        conversation: agent.conversation.conversation_id.as_deref(),
        runtime_generation: agent.conversation.runtime_generation,
        active_turn: agent.conversation.active_turn,
        operation_fence: agent.operation_fence(),
    }
}

// formal: blocked — Project exact persisted operation authority from the legacy lease | funding_reconciliation::worker_and_reconciliation_rules_preserve_refusal_precedence
fn custody(lease: &ActiveOpLease) -> crate::operation_rules::Custody<'_> {
    crate::operation_rules::Custody {
        operation: &lease.op_id,
        fence: lease.op_fence,
        originating_fence: lease.originating_fence(),
        owner_member: &lease.owner_member,
        deadline_ms: lease.deadline_at_ms,
        lease_until_ms: lease.lease_until_ms,
    }
}

// formal: core — Project legacy lease identity and exact kind/phase comparison into the proved renewal qualification | operation_rules::turn_custody
fn same_turn_custody(observed: Option<&ActiveOpLease>, current: Option<&ActiveOpLease>) -> bool {
    crate::operation_rules::turn_custody(
        observed.map(custody),
        current.map(custody),
        observed.zip(current).is_some_and(|(observed, current)| {
            observed.op_kind == current.op_kind && observed.phase == current.phase
        }),
    )
}

// formal: blocked — Project the legacy prompt's immutable fields and attempt counters | funding_reconciliation::worker_and_reconciliation_rules_preserve_refusal_precedence
fn dispatch_identity(record: &FirstMessageRecord) -> crate::operation_rules::DispatchIdentity<'_> {
    crate::operation_rules::DispatchIdentity {
        origin: &record.origin_key,
        text: &record.text,
        digest: &record.payload_sha256,
        attempt: record.attempt,
        recovery_generation: record.recovery_generation,
        dispatch_generation: record.dispatch_generation,
        fence_sequence: record.fence_sequence,
        turn_sequence: record.turn_sequence,
    }
}

// formal: core — Project both legacy prompt observations and initial queued validation into the proved first dispatch qualification | operation_rules::first_dispatch
fn same_first_dispatch(observed: &Agent, current: &Agent) -> bool {
    use crate::operation_rules::{first_dispatch, FirstDispatch};
    let change = match (
        observed.conversation.first_message.as_ref(),
        current.conversation.first_message.as_ref(),
    ) {
        (None, None) => FirstDispatch::Absent,
        (Some(_), None) => FirstDispatch::Removed,
        (None, Some(queued)) => FirstDispatch::New {
            ready: observed.status == AgentStatus::Ready && current.status == AgentStatus::Ready,
            no_active_turns: observed.conversation.active_turn.is_none()
                && current.conversation.active_turn.is_none(),
            queued: queued.state == FirstMessageDelivery::Queued,
            validated: queued.validate().is_ok(),
            identity: dispatch_identity(queued),
        },
        (Some(observed), Some(current)) => FirstDispatch::Existing {
            observed: dispatch_identity(observed),
            current: dispatch_identity(current),
        },
    };
    first_dispatch(change)
}

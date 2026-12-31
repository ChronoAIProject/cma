//! Revalidate the retained prompt before publishing a reconnected receiver.
use layer2_core::sandbox::{
    store::AgentConnectionRecoveryCandidate, Agent, AgentOperationDelivery, AgentOperationFailure,
    AgentOperationIntent, AgentOperationRecord, AgentSettings, FirstMessageRecord,
};

use crate::operation_rules::{
    first_dispatch, DispatchIdentity, DispatchObservation, FirstDispatch, RecoveryIdentity,
    RecoverySettings,
};

use super::settings_recovery::{same_settings_replay, SettingsDelivery, SettingsReplay};

// formal: blocked — The legacy Agent projection and eligibility read supply recovery_identity, same_settings_replay, turn_custody and first_dispatch | skill_cases::settings_recovery_refuses_a_changed_pending_operation
pub fn same_recovery_observation(observed: &Agent, current: &Agent) -> bool {
    crate::operation_rules::recovery_identity(
        recovery_identity(observed),
        recovery_identity(current),
    ) && crate::operation_rules::turn_custody(observed.operation_lease(), current.operation_lease())
        && same_settings_replay(settings_replay(observed), settings_replay(current))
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

// formal: blocked — Borrow the full UpdateSettings record selected by Layer 2 settings_pending for same_settings_replay | skill_cases::settings_recovery_refuses_a_changed_pending_operation
fn settings_replay(agent: &Agent) -> Option<SettingsReplay<'_>> {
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
    } = agent
        .conversation
        .operation
        .as_ref()
        .filter(|_| agent.settings_pending())?;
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
    let [failure_code, failure_detail, failure_at] = failure.as_ref().map_or(
        [None; 3],
        |AgentOperationFailure {
             code,
             detail,
             occurred_at,
         }| {
            [
                Some(code.as_str()),
                Some(detail.as_str()),
                Some(occurred_at.as_str()),
            ]
        },
    );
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
            failure_code,
            failure_detail,
            failure_at,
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

// formal: no decision — Borrow the stored Agent identity, conversation coordinates and optional settings.
fn recovery_identity(agent: &Agent) -> RecoveryIdentity<'_> {
    RecoveryIdentity {
        agent: agent.id.as_str(),
        owner: agent.owner.as_str(),
        created_at: &agent.created_at,
        revision: agent.revision,
        last_seq: agent.conversation.last_seq,
        conversation: agent.conversation.conversation_id.as_deref(),
        runtime_generation: agent.conversation.runtime_generation,
        active_turn: agent.conversation.active_turn,
        operation_fence: agent.operation_fence(),
        settings: agent
            .conversation
            .settings
            .as_ref()
            .map(|settings| RecoverySettings {
                model: &settings.model,
                reasoning_effort: settings.reasoning_effort,
                permission_mode: settings.permission_mode,
                system_prompt: settings.system_prompt.as_deref(),
            }),
    }
}

// formal: no decision — Borrow the stored first-message identity fields unchanged.
fn dispatch_identity(record: &FirstMessageRecord) -> DispatchIdentity<'_> {
    DispatchIdentity {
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

// formal: no decision — Borrow the stored status, active turn and optional first-message identity and delivery state.
fn dispatch_observation(agent: &Agent) -> DispatchObservation<'_> {
    DispatchObservation {
        status: agent.status,
        active_turn: agent.conversation.active_turn,
        message: agent
            .conversation
            .first_message
            .as_ref()
            .map(|record| (record.state, dispatch_identity(record))),
    }
}

// formal: core — Apply first_dispatch to both observations before invoking the existing Layer 2 content validator for a newly recorded message. | operation_rules::first_dispatch
fn same_first_dispatch(observed: &Agent, current: &Agent) -> bool {
    match first_dispatch(
        dispatch_observation(observed),
        dispatch_observation(current),
    ) {
        FirstDispatch::Keep => true,
        FirstDispatch::Refuse => false,
        FirstDispatch::ValidateNew { eligible } => current
            .conversation
            .first_message
            .as_ref()
            .is_some_and(|record| record.validate().is_ok() && eligible),
    }
}

use crate::budget_error::budget_error_code_rule;
use crate::credential_prerequisite_error::credential_prerequisite_error_rule;

verus! {

pub open spec fn agent_operation_code_rule(error: &AgentOperationError, code: &str) -> bool {
    match error {
        AgentOperationError::Budget(reason) => budget_error_code_rule(*reason, code),
        AgentOperationError::Connection(reason) => credential_prerequisite_error_rule(reason, code),
        AgentOperationError::AdmissionPaused => code@ == "admission_paused"@,
        AgentOperationError::ModelFundingUnsupported => code@ == "model_funding_unsupported"@,
        AgentOperationError::ModelFunding(_) => code@ == "model_funding_refused"@,
        AgentOperationError::SessionCapacityUnavailable => code@ == "session_capacity_unavailable"@,
        AgentOperationError::Forbidden => code@ == "forbidden"@,
        AgentOperationError::NotFound => code@ == "agent_not_found"@,
        AgentOperationError::StatusConflict { .. } => code@ == "agent_status_conflict"@,
        AgentOperationError::NoActiveTurn => code@ == "agent_turn_not_active"@,
        AgentOperationError::ApprovalNotPending { .. } => code@ == "agent_approval_not_pending"@,
        AgentOperationError::FirstMessageReserved { .. } => code@ == "agent_first_message_reserved"@,
        AgentOperationError::DispatchInProgress { .. } => code@ == "agent_dispatch_in_progress"@,
        AgentOperationError::DispatchRecoveryRequired { .. } => code@ == "agent_dispatch_recovery_required"@,
        AgentOperationError::CapabilityUnsupported { .. } => code@ == "agent_capability_unsupported"@,
        AgentOperationError::ContentUnsupported => code@ == "agent_content_unsupported"@,
        AgentOperationError::QueueCapacityExceeded { .. } => code@ == "agent_message_queue_full"@,
        AgentOperationError::StaleWorkAuthority => code@ == "agent_work_authority_stale"@,
        AgentOperationError::InvalidRequest(_) => code@ == "invalid_agent_operation"@,
        AgentOperationError::SkillVersionUpgradeUnsupported { .. } => code@ == "agent_skill_version_upgrade_unsupported"@,
        AgentOperationError::SkillUpgradeDisabled => code@ == "agent_skill_upgrade_disabled"@,
        AgentOperationError::SkillHistoryFull => code@ == "agent_skill_history_full"@,
        AgentOperationError::Conflict
        | AgentOperationError::ConfigurationAdmissionConflict
        | AgentOperationError::PreferencesRevisionMismatch => code@ == "agent_operation_conflict"@,
        AgentOperationError::CheckpointInProgress => code@ == "sandbox_checkpoint_in_progress"@,
        AgentOperationError::PreviousTurnConflict => code@ == "agent_previous_turn_conflict"@,
        AgentOperationError::LogCapacityExceeded => code@ == "agent_log_capacity_exceeded"@,
        AgentOperationError::Corrupt(_) => code@ == "stored_agent_corrupt"@,
        AgentOperationError::RuntimeUnavailable(_)
        | AgentOperationError::RuntimeAttachmentUnavailable(_) => code@ == "agent_runtime_unavailable"@,
        AgentOperationError::DeliveryAmbiguous { .. } => code@ == "agent_delivery_ambiguous"@,
        AgentOperationError::OutcomeUnavailable(_) => code@ == "agent_operation_outcome_unavailable"@,
        AgentOperationError::Unavailable(_) => code@ == "agent_operation_unavailable"@,
    }
}

pub open spec fn funding_operation_error_rule(
    error: FundingError, result: AgentOperationError,
) -> bool {
    match result {
        AgentOperationError::ModelFundingUnsupported => error is Unsupported,
        AgentOperationError::ModelFunding(retained) => !(error is Unsupported) && retained == error,
        _ => false,
    }
}

}

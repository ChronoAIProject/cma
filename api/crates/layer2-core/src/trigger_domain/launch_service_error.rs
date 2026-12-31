use super::ExistingAgentChoice;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LaunchServiceError {
    #[error("the Launch owner's billing account has insufficient credits")]
    CreditRestricted,
    #[error("account deletion is in progress")]
    AccountDeletionInProgress,
    #[error("daily visitor Launch allowance exhausted")]
    VisitorQuota {
        limit: u32,
        reset_at: std::time::SystemTime,
    },
    #[error("renewable Sandbox credential setup is required")]
    CredentialSetupRequired,
    #[error("forbidden")]
    Forbidden,
    #[error("Trigger launches are disabled")]
    Disabled,
    #[error("published Trigger not found")]
    TriggerNotFound,
    #[error("Trigger is retired")]
    TriggerRetired,
    #[error("a repeat choice is required")]
    RepeatChoiceRequired { existing: ExistingAgentChoice },
    #[error("launch not found")]
    NotFound,
    #[error("launch is not startable")]
    NotStartable,
    #[error("service requirements remain unsatisfied")]
    RequirementsNotMet { services: Vec<crate::ServiceId> },
    #[error("trust confirmation does not match the reviewed digest")]
    TrustConfirmationMismatch,
    #[error("invalid launch request: {0}")]
    InvalidRequest(String),
    #[error("Idempotency-Key is invalid")]
    InvalidIdempotencyKey,
    #[error("Idempotency-Key is already bound to different launch input")]
    IdempotencyKeyReused,
    #[error("launch event cursor is invalid")]
    InvalidCursor,
    #[error("launch changed while the operation was committed")]
    Conflict,
    #[error("model budget refused the Launch: {0}")]
    Budget(crate::budget::BudgetError),
    #[error("new work is temporarily paused; existing work continues")]
    AdmissionPaused,
    #[error("retained Sandbox capacity is temporarily unavailable")]
    GlobalCapacityReached,
    #[error("launch dependency is unavailable: {0}")]
    Unavailable(String),
    #[error("launch data is not usable: {0}")]
    Corrupt(String),
}

impl LaunchServiceError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::AccountDeletionInProgress => "account_deletion_in_progress",
            Self::CreditRestricted => "insufficient_credits",
            Self::VisitorQuota { .. } => "resource_quota",
            Self::CredentialSetupRequired => "sandbox_credential_setup_required",
            Self::Forbidden => "forbidden",
            Self::Disabled => "triggers_disabled",
            Self::TriggerNotFound => "trigger_not_found",
            Self::TriggerRetired => "trigger_retired",
            Self::RepeatChoiceRequired { .. } => "trigger_repeat_choice_required",
            Self::NotFound => "launch_not_found",
            Self::NotStartable => "launch_not_startable",
            Self::RequirementsNotMet { .. } => "launch_requirements_not_met",
            Self::TrustConfirmationMismatch => "trust_confirmation_mismatch",
            Self::InvalidRequest(_) => "invalid_launch_request",
            Self::InvalidIdempotencyKey => "invalid_idempotency_key",
            Self::IdempotencyKeyReused => "idempotency_key_reused",
            Self::InvalidCursor => "invalid_launch_cursor",
            Self::Conflict => "launch_changed",
            Self::Budget(reason) => reason.code(),
            Self::AdmissionPaused => "admission_paused",
            Self::GlobalCapacityReached => "sandbox_capacity_unavailable",
            Self::Unavailable(_) => "launch_service_unavailable",
            Self::Corrupt(_) => "stored_launch_corrupt",
        }
    }
}

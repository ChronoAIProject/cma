use super::{TriggerError, TriggerId, TriggerReferenceError, TriggerStoreError};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TriggerServiceError {
    #[error("forbidden")]
    Forbidden,
    #[error("trigger not found")]
    NotFound,
    #[error("trigger already exists")]
    Duplicate,
    #[error("trigger draft changed: expected {expected}, found {actual}")]
    Conflict { expected: u64, actual: u64 },
    #[error("trigger has already been published")]
    AlreadyPublished,
    #[error(transparent)]
    Reference(TriggerReferenceError),
    #[error("profile is referenced by published triggers: {trigger_ids:?}")]
    ProfileReferenced { trigger_ids: Vec<TriggerId> },
    #[error(transparent)]
    Validation(TriggerError),
    #[error("trigger dependency is unavailable: {0}")]
    Unavailable(String),
    #[error("trigger data is not usable: {0}")]
    Corrupt(String),
}

impl TriggerServiceError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Forbidden => "forbidden",
            Self::NotFound => "trigger_not_found",
            Self::Duplicate => "trigger_already_exists",
            Self::Conflict { .. } => "trigger_draft_changed",
            Self::AlreadyPublished => "trigger_already_published",
            Self::Reference(error) => error.code(),
            Self::ProfileReferenced { .. } => "profile_referenced_by_published_trigger",
            Self::Validation(error) => error.code,
            Self::Unavailable(_) => "trigger_service_unavailable",
            Self::Corrupt(_) => "stored_trigger_corrupt",
        }
    }
}

impl From<TriggerStoreError> for TriggerServiceError {
    fn from(error: TriggerStoreError) -> Self {
        match error {
            TriggerStoreError::NotFound => Self::NotFound,
            TriggerStoreError::Duplicate => Self::Duplicate,
            TriggerStoreError::Conflict { expected, actual } => Self::Conflict { expected, actual },
            TriggerStoreError::AlreadyPublished => Self::AlreadyPublished,
            TriggerStoreError::Reference(error) => Self::Reference(error),
            TriggerStoreError::ProfileReferenced { trigger_ids } => {
                Self::ProfileReferenced { trigger_ids }
            }
            TriggerStoreError::Unavailable(detail) => Self::Unavailable(detail),
            TriggerStoreError::Corrupt(detail) => Self::Corrupt(detail),
            TriggerStoreError::Validation(error) => Self::Validation(error),
        }
    }
}

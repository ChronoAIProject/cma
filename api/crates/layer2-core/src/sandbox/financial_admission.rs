use crate::SubjectId;

pub mod hold;

#[cfg(test)]
pub(crate) mod test_support;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpendingAction {
    CreateSandbox,
    ResumeSandbox,
    NewConversation,
    ContinueCompute,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RestrictionReason {
    BufferExceeded,
    ServiceLimit,
    AccountSuspended,
}

impl RestrictionReason {
    pub const fn code(self) -> &'static str {
        match self {
            Self::BufferExceeded => "buffer_exceeded",
            Self::ServiceLimit => "service_limit",
            Self::AccountSuspended => "account_suspended",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum FinancialAdmissionError {
    #[error("Sandbox funding restricts this action")]
    Restricted {
        reason: RestrictionReason,
        account_ref: String,
        standing_revision: u64,
        top_up_url: url::Url,
    },
    #[error("Sandbox funding is temporarily unavailable")]
    Unavailable,
}

impl FinancialAdmissionError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Restricted { .. } => "sandbox_funding_restricted",
            Self::Unavailable => "sandbox_funding_unavailable",
        }
    }
}

#[async_trait::async_trait]
pub trait FinancialAdmission: Send + Sync {
    async fn require_current(
        &self,
        owner: &SubjectId,
        action: SpendingAction,
    ) -> Result<(), FinancialAdmissionError>;
}

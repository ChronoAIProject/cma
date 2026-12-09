use crate::{turns::routed::ExecutionError, whatsapp::forms};

pub(crate) enum FormReplyError {
    Form(forms::Error),
    Routed(ExecutionError),
    Timeout,
    PresendBusy,
}
impl From<forms::Error> for FormReplyError {
    fn from(error: forms::Error) -> Self {
        Self::Form(error)
    }
}
impl From<ExecutionError> for FormReplyError {
    fn from(error: ExecutionError) -> Self {
        Self::Routed(error)
    }
}
impl FormReplyError {
    pub(crate) fn into_execution_error(self) -> ExecutionError {
        match self {
            Self::Routed(error) => error,
            Self::PresendBusy => ExecutionError::Busy,
            Self::Timeout => ExecutionError::Uncertain,
            Self::Form(forms::Error::Conflict) => ExecutionError::IdempotencyConflict,
            Self::Form(forms::Error::Revoked) => ExecutionError::AuthorityChanged,
            Self::Form(forms::Error::Pending) => ExecutionError::Busy,
            Self::Form(forms::Error::Invalid | forms::Error::Missing) => ExecutionError::Invalid,
            Self::Form(forms::Error::Unavailable) => ExecutionError::Unavailable,
        }
    }
}

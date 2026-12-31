//! Keep known-aborted driver failures distinct from credential/domain refusals.
use crate::rules::binding_admission_records::map_binding_abort;
use layer2_core::CoreError;

pub enum BindingTransactionError {
    Domain(CoreError),
    Driver(mongodb::error::Error),
}

impl BindingTransactionError {
    // formal: core — Pass the original error variant to the verified conversion. | Layer 2 and MongoDB errors | rules::binding_admission_records::binding_abort_result
    pub fn into_core(
        self,
        unavailable: impl FnOnce(mongodb::error::Error) -> CoreError,
    ) -> CoreError {
        let aborted = match self {
            Self::Domain(error) => Ok(error),
            Self::Driver(error) => Err(error),
        };
        map_binding_abort(aborted, unavailable)
    }
}

impl From<CoreError> for BindingTransactionError {
    // formal: no decision — Wrap the domain error without changing it.
    fn from(error: CoreError) -> Self {
        Self::Domain(error)
    }
}

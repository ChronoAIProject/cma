//! Keep transactional helper failures typed until their owning retry loop.
use super::{
    rules::{admission_error, step_error, StepError},
    ApplyError,
};
use layer2_core::sandbox::SandboxStoreError;
use mongodb::error::Error;

pub type HelperError = StepError<SandboxStoreError, Error>;

impl StepError<SandboxStoreError, Error> {
    // formal: core — Keep the original domain error or pass the unchanged driver error to the supplied converter. | supplied driver conversion | Hand over the error and the converter. | agent_admission_errors::rules::step_error
    pub fn into_store_error(self, driver: fn(Error) -> SandboxStoreError) -> SandboxStoreError {
        step_error(self, driver).error
    }
}

impl From<SandboxStoreError> for HelperError {
    // formal: no decision — Retain the original typed domain error.
    fn from(error: SandboxStoreError) -> Self {
        Self::Domain(error)
    }
}

impl From<HelperError> for ApplyError {
    // formal: core — Preserve the original error category and payload when lifting it into ApplyError. | MongoDB driver error type | Hand over the error. | agent_admission_errors::rules::admission_error
    fn from(error: HelperError) -> Self {
        admission_error(error)
    }
}

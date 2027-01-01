//! Layer 3 error mapping for the process-local native startup breaker.

use std::ops::Deref;

use cma_sandbox_adapter::startup_breaker::StartupBreaker as AdapterStartupBreaker;

use crate::{AdapterError, RuntimeHandle};

#[derive(Default)]
pub(super) struct StartupBreaker(AdapterStartupBreaker);

impl Deref for StartupBreaker {
    type Target = AdapterStartupBreaker;

    // formal: no decision — Borrow the existing breaker state for the other operations.
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl StartupBreaker {
    // formal: no decision — Carry the Adapter hold through the existing Layer 3 error.
    pub(super) fn hold_before_wait(&self, handle: &RuntimeHandle) -> Option<AdapterError> {
        self.0
            .hold_before_wait(handle)
            .map(AdapterError::RuntimeStartupHold)
    }

    // formal: no decision — Carry the same success or bound hold into the Layer 3 result.
    pub(super) fn admit(&self, handle: &RuntimeHandle) -> crate::Result<()> {
        self.0
            .admit(handle)
            .map_err(AdapterError::RuntimeStartupHold)
    }
}

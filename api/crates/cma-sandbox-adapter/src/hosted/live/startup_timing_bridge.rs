//! Bind the lower startup timer to the current Layer 3 transport authority.
use crate::startup_timing as timer;
use std::ops::{Deref, DerefMut};

pub(super) use timer::{initialize_id, with_operation};

// formal: blocked — Borrow the current transport authority, if present, and read its exact owner. | Tokio task-local authority and trait object | Absence yields None; presence returns the original owner coordinates. | hosted::live::startup_timing::tests::attachment_correlation_uses_the_actual_task_owner
fn current_owner() -> Option<cma_runtime_wire::owner_protocol::TransportOwner> {
    crate::owner_protocol::current_authority().map(|authority| authority.owner())
}

// formal: blocked — Bind the original owner observer to the lower attachment correlation. | SHA-256, atomic ordinal and the scoped owner observer | Supply the actual current owner and retain the original attachment digest budget. | hosted::live::startup_timing::tests::attachment_correlation_uses_the_actual_task_owner
pub(super) fn attachment_id() -> String {
    timer::attachment_id(current_owner)
}

pub(super) struct StartupTiming(timer::StartupTiming);

impl StartupTiming {
    // formal: no decision — Supply the current owner observer to the lower timer.
    pub(super) fn new() -> Self {
        Self(timer::StartupTiming::new(current_owner))
    }

    // formal: no decision — Pass the original correlation and owner observer to the lower timer.
    pub(super) fn for_agent(correlation_digest: String) -> Self {
        Self(timer::StartupTiming::for_agent(correlation_digest, current_owner))
    }
}

impl Deref for StartupTiming {
    type Target = timer::StartupTiming;

    // formal: no decision — Borrow the exact lower timer.
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for StartupTiming {
    // formal: no decision — Borrow the exact lower timer mutably.
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

#[cfg(test)]
#[path = "startup_timing_tests.rs"]
pub(super) mod tests;

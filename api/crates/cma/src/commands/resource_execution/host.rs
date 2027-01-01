//! CMA worker supervision and fixtures for retained resource revocations.

#[cfg(test)]
use cma_conversation_service::resource_effect_reconciliation as reconciliation;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "R3 sweep awaits qualified production composition")
)]
#[path = "sweep_host.rs"]
mod sweep;
#[cfg(test)]
mod tests;

#[cfg(test)]
use cma_conversation_service::resource_participants as participants;
use cma_conversation_service::resource_revocation::{PendingPage, Progress, RevocationWorker};
use layer2_core::resource_access::execution::{ExecutionError, ExecutionResult};
use layer3_adapter::resource_execution_protocol as wire;
use std::sync::Arc;

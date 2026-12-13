//! Content-free diagnostics for one bounded command preparation attempt.

use super::AdmittedAgentCommand;
use crate::resource_access::{AccessError, ResourceAccessError, ResourceAccessStoreError};
use std::future::Future;
use tokio::time::Instant;

pub const INTERRUPT_TIMING_TARGET: &str = "cma_interrupt_timing";

/// Aggregate retries in memory. Never invoke a log sink between the lookup,
/// transactional bind and guarded send.
#[derive(Default)]
pub(in crate::sandbox) struct InterruptTiming<'a> {
    command: Option<&'a crate::ids::AgentCommandId>,
    runtime_lookup_us: u64,
    dispatch_bind_us: u64,
    bind_attempts: usize,
    bound: bool,
}

impl<'a> InterruptTiming<'a> {
    pub(in crate::sandbox) fn new(claim: Option<&'a super::CommandClaim>) -> Self {
        Self {
            command: claim.map(|claim| &claim.command_id),
            ..Self::default()
        }
    }

    pub(in crate::sandbox) async fn lookup<T>(&mut self, work: impl Future<Output = T>) -> T {
        let start = self.command.map(|_| Instant::now());
        let result = work.await;
        if let Some(start) = start {
            self.runtime_lookup_us += start.elapsed().as_micros() as u64;
        }
        result
    }

    pub(in crate::sandbox) async fn bind<T, E>(
        &mut self,
        work: impl Future<Output = Result<T, E>>,
    ) -> Result<T, E> {
        let start = self.command.map(|_| Instant::now());
        let result = work.await;
        if let Some(start) = start {
            self.dispatch_bind_us += start.elapsed().as_micros() as u64;
            self.bind_attempts += 1;
            self.bound = result.is_ok();
        }
        result
    }
}

impl Drop for InterruptTiming<'_> {
    fn drop(&mut self) {
        if let Some(id) = self.command {
            macro_rules! report {
                ($level:expr) => {
                    tracing::event!(target: INTERRUPT_TIMING_TARGET, parent: None, $level,
                        event = "interrupt_timing", command_id = %format_args!("{:.128}", id.as_str()),
                        runtime_lookup_us = self.runtime_lookup_us, dispatch_bind_us = self.dispatch_bind_us,
                        bind_attempts = self.bind_attempts, bound = self.bound,
                        "Measured completed interrupt operations");
                };
            }
            if self.bound {
                report!(tracing::Level::DEBUG);
            } else {
                report!(tracing::Level::WARN);
            }
        }
    }
}

/// Observe a boundary without formatting errors, credentials, actors or input.
/// Cancellation (including the worker's IO timeout) must also leave evidence.
/// Each invocation emits at most one warning, with fixed kinds and bounded IDs.
pub async fn observe_command_preparation<T, E>(
    command: &AdmittedAgentCommand,
    boundary: &'static str,
    work: impl std::future::Future<Output = Result<T, E>>,
    error_kind: impl FnOnce(&E) -> &'static str,
) -> Result<T, E> {
    let mut observation = Observation {
        command,
        boundary,
        completed: false,
    };
    let result = work.await;
    observation.completed = true;
    if let Err(error) = &result {
        observation.warn(error_kind(error));
    }
    result
}

struct Observation<'a> {
    command: &'a AdmittedAgentCommand,
    boundary: &'static str,
    completed: bool,
}

impl Observation<'_> {
    fn warn(&self, error_kind: &'static str) {
        let envelope = &self.command.receipt.envelope;
        tracing::warn!(
            event = "command_preparation",
            command_id = %envelope.command_id.as_str().chars().take(128).collect::<String>(),
            agent_id = %envelope.agent_id.as_str().chars().take(128).collect::<String>(),
            boundary = self.boundary,
            error_kind,
            "Queued command preparation did not complete successfully"
        );
    }
}

impl Drop for Observation<'_> {
    fn drop(&mut self) {
        if !self.completed {
            self.warn("cancelled");
        }
    }
}

pub fn command_access_error_kind(error: &ResourceAccessError) -> &'static str {
    match error {
        ResourceAccessError::AccountDeletionInProgress => "account_deletion_in_progress",
        ResourceAccessError::Access(AccessError::NotFound)
        | ResourceAccessError::Store(ResourceAccessStoreError::NotFound) => "resource_not_found",
        ResourceAccessError::Access(AccessError::RevalidationRequired) => "revalidation_required",
        ResourceAccessError::Access(_) => "access_refused",
        ResourceAccessError::Store(ResourceAccessStoreError::Conflict) => "authorization_changed",
        ResourceAccessError::OwnerAgentSandboxMissing
        | ResourceAccessError::Store(
            ResourceAccessStoreError::Corrupt | ResourceAccessStoreError::AgentSandboxAbsent(_),
        ) => "authorization_corrupt",
        ResourceAccessError::Store(ResourceAccessStoreError::Unavailable) => "store_unavailable",
        ResourceAccessError::Store(_) => "authorization_store_refused",
        ResourceAccessError::Membership(_) => "membership_unavailable",
    }
}

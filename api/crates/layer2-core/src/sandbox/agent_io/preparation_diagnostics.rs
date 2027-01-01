//! Content-free diagnostics for one bounded command preparation attempt.

use super::AdmittedAgentCommand;
use crate::resource_access::{AccessError, ResourceAccessError, ResourceAccessStoreError};
use std::future::Future;
use tokio::time::Instant;

pub const INTERRUPT_TIMING_TARGET: &str = "cma_interrupt_timing";

/// First failed predicate in a single claimed interrupt bind, before rollback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InterruptBindReject {
    MemberAdmission,
    ManagerMember,
    AgentOwner,
    LaneClaim,
    CommandClaim,
    QueueExpired,
    TargetTurn,
    RuntimeGeneration,
    Authorization,
    ParentFence,
    Publication,
}

struct BindObservation {
    command: String,
    deadline_ms: i64,
    first: std::cell::OnceCell<(InterruptBindReject, i64)>,
}

tokio::task_local! {
    static BIND: BindObservation;
}

impl InterruptBindReject {
    pub async fn observe<T>(command: &str, deadline: &str, work: impl Future<Output = T>) -> T {
        let Some(seconds) = crate::seconds_from_rfc3339(deadline) else {
            return work.await;
        };
        let observation = BindObservation {
            command: command.to_owned(),
            deadline_ms: seconds as i64 * 1000,
            first: Default::default(),
        };
        BIND.scope(observation, work).await
    }

    pub fn record(self) {
        let _ = BIND.try_with(|observation| {
            observation.first.get_or_init(|| {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default();
                (self, observation.deadline_ms - now.as_millis() as i64)
            });
        });
    }

    /// Only shorten waits for the exact bind in progress. The ledger still
    /// validates the current claim and queue deadline inside the transaction.
    pub fn bind_deadline(command: &str) -> Option<Instant> {
        BIND.try_with(|bind| {
            if bind.command != command {
                return None;
            }
            let now = Instant::now();
            let deadline =
                std::time::UNIX_EPOCH + std::time::Duration::from_millis(bind.deadline_ms as u64);
            now.checked_add(
                deadline
                    .duration_since(std::time::SystemTime::now())
                    .unwrap_or_default(),
            )
        })
        .ok()
        .flatten()
    }

    pub fn when(self, rejected: bool) -> bool {
        if rejected {
            self.record();
        }
        rejected
    }

    pub fn first(command: &str) -> Option<(Self, i64)> {
        BIND.try_with(|observation| {
            if observation.command == command {
                observation.first.get().copied()
            } else {
                None
            }
        })
        .ok()
        .flatten()
    }
}

/// Aggregate retries in memory. Never invoke a log sink between the lookup,
/// transactional bind and guarded send.
#[derive(Default)]
pub struct InterruptTiming<'a> {
    command: Option<&'a crate::ids::AgentCommandId>,
    pub(in crate::sandbox) queue_deadline: Option<&'a str>,
    runtime_lookup_us: u64,
    dispatch_bind_us: u64,
    bind_attempts: usize,
    bound: bool,
    send_started: Option<Instant>,
    settle_started: Option<Instant>,
    settled: bool,
}

impl<'a> InterruptTiming<'a> {
    pub fn new(claim: Option<&'a super::CommandClaim>) -> Self {
        Self {
            command: claim.map(|claim| &claim.command_id),
            ..Self::default()
        }
    }

    // formal: no decision — Record the exact borrowed deadline for the observed command.
    pub fn set_queue_deadline(&mut self, deadline: Option<&'a str>) {
        self.queue_deadline = deadline;
    }

    pub fn start_send(&mut self) {
        self.send_started = Some(Instant::now());
    }

    pub fn start_settlement(&mut self) {
        self.settle_started = Some(Instant::now());
    }

    pub fn finish(&mut self, success: bool) {
        self.settled = success;
    }

    pub async fn lookup<T>(&mut self, work: impl Future<Output = T>) -> T {
        let start = self.command.map(|_| Instant::now());
        let result = work.await;
        if let Some(start) = start {
            self.runtime_lookup_us += start.elapsed().as_micros() as u64;
        }
        result
    }

    pub async fn bind<T, E>(
        &mut self,
        work: impl Future<Output = Result<T, E>>,
    ) -> Result<T, E> {
        let start = self.command.map(|_| Instant::now());
        let result = match self.command.zip(self.queue_deadline) {
            Some((id, deadline)) => InterruptBindReject::observe(id.as_str(), deadline, work).await,
            None => work.await,
        };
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
                ($level:expr $(, $key:ident = $value:expr)*) => {
                    tracing::event!(target: INTERRUPT_TIMING_TARGET, parent: None, $level,
                        event = "interrupt_timing", command_id = %format_args!("{:.128}", id.as_str()),
                        runtime_lookup_us = self.runtime_lookup_us, dispatch_bind_us = self.dispatch_bind_us,
                        bind_attempts = self.bind_attempts, bound = self.bound,
                        $($key = $value,)*
                        "Measured completed interrupt operations");
                };
            }
            if let Some(started) = self.send_started {
                let end = Instant::now();
                let settlement = self.settle_started.unwrap_or(end);
                let guarded_send_us = (settlement - started).as_micros() as u64;
                let settle_us = (end - settlement).as_micros() as u64;
                if !self.settled || guarded_send_us + settle_us >= 100_000 {
                    report!(
                        tracing::Level::WARN,
                        guarded_send_us = guarded_send_us,
                        settle_us = settle_us
                    );
                    return;
                }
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

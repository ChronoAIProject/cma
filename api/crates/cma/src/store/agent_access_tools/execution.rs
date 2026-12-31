//! Parent-scoped write coordination and single-deadline retry budgeting.
use std::time::Duration;

use crate::store::transaction_terminal::{GuardedTerminal as _, QuarantinedSession};
use tokio::time::{timeout_at, Instant};

use super::commit_receipt::ReceiptResolution;
use super::*;

/// Single absolute budget covering lock admission, confirmed-aborted retries,
/// and unknown-commit receipt resolution. Stays strictly below the 5-second
/// adapter tool enrollment/confirmation timeout while exceeding the 2.4-second
/// owned-recorder wait exercised in integration tests.
pub(super) const OPERATION_DEADLINE: Duration = Duration::from_millis(4_000);

pub(super) fn retry_delay(attempt: usize, jitter: u64) -> Duration {
    if attempt == 0 {
        return Duration::ZERO;
    }
    let base_ms = 20_u64 << (attempt - 1).min(4);
    let jitter_ms = jitter.rotate_left(attempt as u32) % 32;
    Duration::from_millis(base_ms + jitter_ms)
}

pub(super) fn bounded_retry_sleep(
    attempt: usize,
    jitter: u64,
    now: Instant,
    deadline: Instant,
) -> Option<Duration> {
    let remaining = deadline.checked_duration_since(now)?;
    if remaining.is_zero() {
        return None;
    }
    let delay = retry_delay(attempt, jitter);
    (delay < remaining).then_some(delay)
}

pub(super) fn remaining_until(deadline: Instant) -> Option<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|remaining| !remaining.is_zero())
}

pub(super) fn owner_is_stale(agent: Option<&AgentId>) -> bool {
    agent.is_some_and(|agent_id| {
        layer2_core::agent_ownership::execution_authority()
            .filter(|authority| authority.token.agent_id == *agent_id)
            .is_some_and(|authority| !authority.is_current())
    })
}

impl MongoAgentAccessToolSource {
    fn with_isolated_store(&self, store: MongoSandboxStore) -> Self {
        Self {
            standing: Arc::clone(&self.standing),
            store: Arc::new(store),
            records: Arc::clone(&self.records),
            operation_deadline: self.operation_deadline,
        }
    }

    fn compute_deadline(&self, agent: Option<&AgentId>) -> layer3_adapter::Result<Instant> {
        let mut deadline = Instant::now() + self.operation_deadline;
        if let Some(agent_id) = agent {
            if let Some(authority) = layer2_core::agent_ownership::execution_authority()
                .filter(|authority| authority.token.agent_id == *agent_id)
            {
                let Some(owner_deadline) = authority.established_deadline() else {
                    return Err(refused());
                };
                deadline = deadline.min(owner_deadline);
            }
        }
        let Ok(chain) = layer2_core::sandbox::store::WorkAuthority::current() else {
            return Err(unavailable(()));
        };
        for authority in &chain {
            let Ok(work_deadline) = authority.deadline() else {
                return Err(unavailable(()));
            };
            deadline = deadline.min(work_deadline);
        }
        Ok(deadline)
    }

    pub(super) async fn run(&self, operation: Operation<'_>) -> layer3_adapter::Result<Outcome> {
        enum AttemptOutcome {
            Done(layer3_adapter::Result<Outcome>),
            Retry,
            UnknownCommit {
                result: Outcome,
                receipt: Option<records::WrittenReceipt>,
                operation_time: Option<mongodb::bson::Timestamp>,
                reason: &'static str,
            },
        }

        // Scheduling only: all lineage, owner-epoch, lease and capability checks
        // remain inside every transaction, including cross-replica write fences.
        let agent = operation.agent_id();
        let deadline = self.compute_deadline(agent.as_ref())?;
        if owner_is_stale(agent.as_ref()) {
            operation.diagnostic("authority", "owner_stale", 0);
            return Err(refused());
        }
        if self.store.transaction_quarantine.is_saturated() {
            operation.diagnostic("quarantine_capacity", "capacity_exhausted", 0);
            return Err(AdapterError::TransactionCleanupCapacityExhausted);
        }
        if let Operation::Setup(capability) = &operation {
            match self.setup_fast(capability, deadline).await {
                setup_fast::FastSetup::Confirmed => return Ok(Outcome::Confirmed),
                setup_fast::FastSetup::Refused => {
                    operation.diagnostic("read_write", "authority_rejected", 0);
                    return Err(refused());
                }
                setup_fast::FastSetup::Erasing => return Err(AdapterError::AccessRevoked),
                setup_fast::FastSetup::Unavailable(category) => {
                    operation.diagnostic("read_write", category, 0);
                    return Err(unavailable(()));
                }
                setup_fast::FastSetup::Fallback => {}
            }
        }
        let parent = self
            .resolve_parent_sandbox(&operation, agent.as_ref(), deadline)
            .await?;
        let _agent_writer = match agent.as_ref() {
            Some(id) => Some(
                self.store
                    .agent_writes
                    .lock_until(id, deadline)
                    .await
                    .ok_or_else(|| {
                        operation.diagnostic("admission", "deadline_exceeded", 0);
                        unavailable(())
                    })?,
            ),
            None => None,
        };
        let jitter = uuid::Uuid::new_v4().as_u128() as u64;
        let mut attempt: usize = 0;
        loop {
            if owner_is_stale(agent.as_ref()) {
                operation.diagnostic("authority", "owner_stale", attempt);
                return Err(refused());
            }
            if attempt > 0 {
                let Some(delay) = bounded_retry_sleep(attempt, jitter, Instant::now(), deadline)
                else {
                    operation.diagnostic("retry", "deadline_exceeded", attempt - 1);
                    return Err(unavailable(()));
                };
                tokio::time::sleep(delay).await;
                if owner_is_stale(agent.as_ref()) {
                    operation.diagnostic("authority", "owner_stale", attempt);
                    return Err(refused());
                }
            }
            // Reserve bounded cleanup capacity immediately before acquiring the
            // parent Sandbox lock or starting a transaction so genuinely busy
            // cleanup returns a distinct capacity error immediately.
            let Ok(cleanup_slot) = self.store.transaction_quarantine.try_reserve() else {
                operation.diagnostic("quarantine_capacity", "capacity_exhausted", attempt);
                return Err(AdapterError::TransactionCleanupCapacityExhausted);
            };
            // Coordinate sibling writers sharing the same parent Sandbox before
            // opening a MongoDB snapshot; release before any backoff sleep or
            // read-only unknown-commit reconciliation so one Agent cannot hold
            // the parent queue past its single absolute deadline.
            let parent_writer = match parent.as_ref() {
                Some(sandbox_id) => Some(
                    self.store
                        .agent_writes
                        .lock_sandbox_until(sandbox_id, deadline)
                        .await
                        .ok_or_else(|| {
                            operation.diagnostic("parent_admission", "deadline_exceeded", attempt);
                            unavailable(())
                        })?,
                ),
                None => None,
            };
            if remaining_until(deadline).is_none() {
                operation.diagnostic("retry", "deadline_exceeded", attempt);
                return Err(unavailable(()));
            }
            let epoch = match self.store.transaction_quarantine.checkout_client() {
                Ok(epoch) => epoch,
                Err(error) => {
                    operation.diagnostic("isolated_client", driver_category(&error), attempt);
                    return Err(unavailable(()));
                }
            };
            let session = match timeout_at(deadline, epoch.client().start_session()).await {
                Ok(Ok(session)) => session,
                Ok(Err(error)) => {
                    operation.diagnostic("start_session", driver_category(&error), attempt);
                    if is_transient(&error) && remaining_until(deadline).is_some() {
                        attempt += 1;
                        continue;
                    }
                    return Err(unavailable(()));
                }
                Err(_) => {
                    operation.diagnostic("start_session", "deadline_exceeded", attempt);
                    return Err(unavailable(()));
                }
            };
            let isolated_client = epoch.client().clone();
            let (mut session, quarantine) = QuarantinedSession::new(session, epoch, cleanup_slot);
            let isolated =
                self.with_isolated_store(self.store.with_isolated_client(&isolated_client));
            drop(isolated_client);
            let step = crate::store::work_publication::scope_if_active(
                &isolated.store,
                quarantine.run(async {
                    session.arm();
                    match timeout_at(deadline, start_transaction(session.as_mut())).await {
                        Ok(Ok(())) => {}
                        Ok(Err(error)) => {
                            session.disarm();
                            operation.diagnostic(
                                "start_transaction",
                                driver_category(&error),
                                attempt,
                            );
                            if is_transient(&error) && remaining_until(deadline).is_some() {
                                return AttemptOutcome::Retry;
                            }
                            return AttemptOutcome::Done(Err(unavailable(())));
                        }
                        Err(_) => {
                            session.quarantine();
                            operation.diagnostic("start_transaction", "deadline_exceeded", attempt);
                            return AttemptOutcome::Done(Err(unavailable(())));
                        }
                    }
                    let executed = timeout_at(deadline, async {
                        let raw = session.as_mut();
                        match &operation {
                            Operation::Resolve(runtime, request, fence, numbered) => isolated
                                .resolve_in(runtime, request, *fence, numbered.as_ref(), raw)
                                .await
                                .map(|(binding, receipt)| (Outcome::Resolved(binding), receipt)),
                            Operation::Confirm(binding, conversation, numbered) => isolated
                                .confirm_in(binding, conversation, numbered.as_ref(), raw)
                                .await
                                .map(|receipt| (Outcome::Confirmed, Some(receipt))),
                            Operation::Authenticate(capability) => isolated
                                .authenticate_in(capability, raw)
                                .await
                                .map(|identity| (Outcome::Authenticated(Box::new(identity)), None)),
                            Operation::Transport(binding, origin, conversation, sequence) => {
                                isolated
                                    .transport_in(binding, *origin, conversation, *sequence, raw)
                                    .await
                                    .map(|(binding, receipt)| {
                                        (Outcome::Resolved(Some(binding)), receipt)
                                    })
                            }
                            Operation::Setup(capability) => isolated
                                .setup_in(capability, raw)
                                .await
                                .map(|()| (Outcome::Confirmed, None)),
                        }
                    })
                    .await;
                    let (result, receipt) = match executed {
                        Ok(Ok(value)) => value,
                        Err(_) => {
                            session.quarantine();
                            operation.diagnostic("read_write", "deadline_exceeded", attempt);
                            return AttemptOutcome::Done(Err(unavailable(())));
                        }
                        Ok(Err(error)) => {
                            let aborted = timeout_at(deadline, session.as_mut().abort_guarded())
                                .await
                                .is_ok();
                            if aborted {
                                session.disarm();
                            } else {
                                session.quarantine();
                            }
                            return match error {
                                Error::Driver(error) => {
                                    operation.diagnostic(
                                        "read_write",
                                        driver_category(&error),
                                        attempt,
                                    );
                                    if aborted
                                        && is_confirmed_body_retry(&error)
                                        && remaining_until(deadline).is_some()
                                    {
                                        AttemptOutcome::Retry
                                    } else {
                                        AttemptOutcome::Done(Err(unavailable(())))
                                    }
                                }
                                Error::Erasing => {
                                    AttemptOutcome::Done(Err(AdapterError::AccessRevoked))
                                }
                                Error::Refused => {
                                    operation.diagnostic(
                                        "read_write",
                                        "authority_rejected",
                                        attempt,
                                    );
                                    AttemptOutcome::Done(Err(refused()))
                                }
                                Error::StartupCredentialRotationPending => {
                                    const REASON: &str = "startup_credential_rotation_pending";
                                    operation.diagnostic("read_write", REASON, attempt);
                                    AttemptOutcome::Done(Err(AdapterError::Unavailable(
                                        REASON.into(),
                                    )))
                                }
                                Error::Unavailable => {
                                    operation.diagnostic(
                                        "read_write",
                                        "storage_unavailable",
                                        attempt,
                                    );
                                    AttemptOutcome::Done(Err(unavailable(())))
                                }
                            };
                        }
                    };
                    if owner_is_stale(agent.as_ref()) {
                        if timeout_at(deadline, session.as_mut().abort_guarded())
                            .await
                            .is_ok()
                        {
                            session.disarm();
                        } else {
                            session.quarantine();
                        }
                        operation.diagnostic("authority", "owner_stale", attempt);
                        return AttemptOutcome::Done(Err(refused()));
                    }
                    if remaining_until(deadline).is_none() {
                        session.quarantine();
                        operation.diagnostic("commit", "deadline_exceeded", attempt);
                        return AttemptOutcome::Done(Err(unavailable(())));
                    }
                    // Setup discovery is strictly read-only; release the snapshot
                    // without a majority write-concern commit round-trip.
                    if matches!(operation, Operation::Setup(_)) {
                        if matches!(
                            timeout_at(deadline, session.as_mut().abort_guarded()).await,
                            Ok(Ok(()))
                        ) {
                            session.disarm();
                        } else {
                            session.quarantine();
                        }
                        return AttemptOutcome::Done(Ok(result));
                    }
                    match timeout_at(deadline, commit_transaction(session.as_mut())).await {
                        Ok(CommitOutcome::Committed) => {
                            session.disarm();
                            AttemptOutcome::Done(Ok(result))
                        }
                        Ok(CommitOutcome::Retry(_)) => {
                            session.disarm();
                            operation.diagnostic("commit", "transient_transaction", attempt);
                            if remaining_until(deadline).is_some() {
                                AttemptOutcome::Retry
                            } else {
                                AttemptOutcome::Done(Err(unavailable(())))
                            }
                        }
                        Ok(CommitOutcome::Failed(_)) => {
                            session.disarm();
                            operation.diagnostic("commit", "driver_failure", attempt);
                            AttemptOutcome::Done(Err(unavailable(())))
                        }
                        Ok(CommitOutcome::Unknown(_)) => {
                            let operation_time = session.operation_time();
                            session.disarm();
                            AttemptOutcome::UnknownCommit {
                                result,
                                receipt,
                                operation_time,
                                reason: "unknown_commit",
                            }
                        }
                        Err(_) => {
                            let operation_time = session.operation_time();
                            session.quarantine();
                            AttemptOutcome::UnknownCommit {
                                result,
                                receipt,
                                operation_time,
                                reason: "deadline_exceeded",
                            }
                        }
                    }
                }),
            )
            .await;
            drop(isolated);
            drop(session);
            match step {
                AttemptOutcome::Done(outcome) => return outcome,
                AttemptOutcome::Retry => {
                    attempt += 1;
                    continue;
                }
                AttemptOutcome::UnknownCommit {
                    result,
                    receipt,
                    operation_time,
                    reason,
                } => {
                    operation.diagnostic("commit", reason, attempt);
                    drop(parent_writer);
                    let Some(receipt) = receipt else {
                        return Err(unavailable(()));
                    };
                    // Never start a second enrollment/mutation transaction without a
                    // confirmed abort; only read-only receipt reconciliation is allowed
                    // within the remaining original deadline.
                    return match self
                        .resolve_unknown_commit(&receipt, operation_time, deadline)
                        .await
                    {
                        ReceiptResolution::Committed => Ok(result),
                        ReceiptResolution::Refused => Err(refused()),
                        ReceiptResolution::Erasing => Err(AdapterError::AccessRevoked),
                        ReceiptResolution::Indeterminate => Err(unavailable(())),
                    };
                }
            }
        }
    }
}

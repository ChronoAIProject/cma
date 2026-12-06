//! Parent-scoped write coordination and single-deadline retry budgeting.
use std::time::Duration;

use crate::store::transaction_terminal::{GuardedTerminal as _, QuarantinedSession};
use layer2_core::SandboxId;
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

    async fn resolve_parent_sandbox(
        &self,
        operation: &Operation<'_>,
        agent: Option<&AgentId>,
        deadline: Instant,
    ) -> layer3_adapter::Result<Option<SandboxId>> {
        match operation {
            Operation::Setup(_) => return Ok(None),
            Operation::Resolve(_, _, _, Some(numbered))
            | Operation::Confirm(_, _, Some(numbered)) => {
                if let Some(id) = numbered.sandbox_id() {
                    return Ok(Some(id));
                }
            }
            Operation::Authenticate(capability) => {
                return self.lookup_capability_sandbox(capability, deadline).await;
            }
            _ => {}
        }
        let Some(agent_id) = agent else {
            return Ok(None);
        };
        self.lookup_agent_sandbox(agent_id, deadline).await
    }

    async fn lookup_agent_sandbox(
        &self,
        agent_id: &AgentId,
        deadline: Instant,
    ) -> layer3_adapter::Result<Option<SandboxId>> {
        let jitter = uuid::Uuid::new_v4().as_u128() as u64;
        let mut attempt = 0;
        loop {
            if attempt > 0 {
                let Some(delay) = bounded_retry_sleep(attempt, jitter, Instant::now(), deadline)
                else {
                    return Err(unavailable(()));
                };
                tokio::time::sleep(delay).await;
            }
            let Some(remaining) = remaining_until(deadline) else {
                return Err(unavailable(()));
            };
            match timeout_at(
                deadline,
                self.store
                    .agents
                    .find_one(doc! {"_id": agent_id.as_str()})
                    .projection(doc! {"sandbox_id": 1})
                    .max_time(remaining),
            )
            .await
            {
                Ok(Ok(Some(document))) => {
                    return Ok(document
                        .get_str("sandbox_id")
                        .ok()
                        .filter(|id| !id.is_empty())
                        .map(|id| SandboxId(id.to_owned())));
                }
                Ok(Ok(None)) => return Ok(None),
                Ok(Err(error)) if is_transient(&error) => {
                    attempt += 1;
                }
                Ok(Err(_)) | Err(_) => return Err(unavailable(())),
            }
        }
    }

    async fn lookup_capability_sandbox(
        &self,
        capability: &str,
        deadline: Instant,
    ) -> layer3_adapter::Result<Option<SandboxId>> {
        let id = records::hash(capability);
        let jitter = uuid::Uuid::new_v4().as_u128() as u64;
        let mut attempt = 0;
        loop {
            if attempt > 0 {
                let Some(delay) = bounded_retry_sleep(attempt, jitter, Instant::now(), deadline)
                else {
                    return Err(unavailable(()));
                };
                tokio::time::sleep(delay).await;
            }
            let Some(remaining) = remaining_until(deadline) else {
                return Err(unavailable(()));
            };
            match timeout_at(
                deadline,
                self.store
                    .agent_access_tools
                    .find_one(doc! {"_id": &id})
                    .projection(doc! {"record.scope.creation.sandbox_id": 1})
                    .max_time(remaining),
            )
            .await
            {
                Ok(Ok(Some(document))) => {
                    return Ok(document
                        .get_document("record")
                        .ok()
                        .and_then(|record| record.get_document("scope").ok())
                        .and_then(|scope| scope.get_document("creation").ok())
                        .and_then(|creation| creation.get_str("sandbox_id").ok())
                        .filter(|id| !id.is_empty())
                        .map(|id| SandboxId(id.to_owned())));
                }
                Ok(Ok(None)) => return Ok(None),
                Ok(Err(error)) if is_transient(&error) => {
                    attempt += 1;
                }
                Ok(Err(_)) | Err(_) => return Err(unavailable(())),
            }
        }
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
            // Reserve bounded cleanup capacity before acquiring the parent
            // Sandbox lock or starting a transaction so saturated cleanup fails
            // within the original deadline without hoarding parent locks.
            let Some(cleanup_slot) = self.store.transaction_quarantine.reserve(deadline).await
            else {
                operation.diagnostic("quarantine_capacity", "deadline_exceeded", attempt);
                return Err(unavailable(()));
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
            let session = match timeout_at(deadline, self.store.client.start_session()).await {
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
            let (mut session, quarantine) = QuarantinedSession::new(session, cleanup_slot);
            let step = quarantine
                .run(async {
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
                            Operation::Resolve(runtime, request, fence, numbered) => self
                                .resolve_in(runtime, request, *fence, numbered.as_ref(), raw)
                                .await
                                .map(|(binding, receipt)| (Outcome::Resolved(binding), receipt)),
                            Operation::Confirm(binding, conversation, numbered) => self
                                .confirm_in(binding, conversation, numbered.as_ref(), raw)
                                .await
                                .map(|receipt| (Outcome::Confirmed, Some(receipt))),
                            Operation::Authenticate(capability) => self
                                .authenticate_in(capability, raw)
                                .await
                                .map(|identity| (Outcome::Authenticated(Box::new(identity)), None)),
                            Operation::Transport(binding, origin, conversation, sequence) => self
                                .transport_in(binding, *origin, conversation, *sequence, raw)
                                .await
                                .map(|(binding, receipt)| {
                                    (Outcome::Resolved(Some(binding)), receipt)
                                }),
                            Operation::Setup(capability) => self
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
                })
                .await;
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

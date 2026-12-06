//! Live Restart custody renewal tracking, cancellation, and explicit retry classification.
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use layer2_core::agent_ownership::{
    Authority, LifecycleLeaseClaim, LifecycleResource, OwnershipCoordinator, TrackedLifecycleLease,
};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::AgentStatus;
use layer2_core::AgentId;
use layer3_adapter::AdapterError;

use super::restart_spans::RestartTrace;

pub(super) const DEFAULT_TRANSIENT_RETRY_MS: u64 = 250;
pub(super) const HOLD_RETRY_MS: u64 = 500;
pub(super) const DEADLINE_ROLLBACK_WAKE_MS: u64 = 100;
pub(super) const MIN_RETRY_WAKE_MS: u64 = 50;
pub(super) const MAX_RETRY_WAKE_MS: u64 = 5_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum CustodyStop {
    DeadlineExceeded {
        old_expiry_ms: i64,
        now_ms: i64,
    },
    CustodyLost {
        reason: &'static str,
        old_expiry_ms: i64,
        now_ms: i64,
    },
    LeaseExpired {
        old_expiry_ms: i64,
        now_ms: i64,
    },
    OpenTimeout {
        old_expiry_ms: i64,
        now_ms: i64,
    },
}

impl CustodyStop {
    pub(super) fn reason(&self) -> &'static str {
        match self {
            Self::DeadlineExceeded { .. } => "deadline_exceeded",
            Self::CustodyLost { reason, .. } => reason,
            Self::LeaseExpired { .. } => "lease_expired",
            Self::OpenTimeout { .. } => "open_timeout",
        }
    }

    pub(super) fn now_ms(&self) -> i64 {
        match self {
            Self::DeadlineExceeded { now_ms, .. }
            | Self::CustodyLost { now_ms, .. }
            | Self::LeaseExpired { now_ms, .. }
            | Self::OpenTimeout { now_ms, .. } => *now_ms,
        }
    }
}

pub(super) struct RestartCustody {
    tracked: Arc<TrackedLifecycleLease>,
    authority: Option<Arc<Authority>>,
    initial_lease: ActiveOpLease,
    latest_lease: Mutex<ActiveOpLease>,
    clock_sample: tokio::time::Instant,
    server_now_ms: i64,
    enforce_execution_deadline: bool,
}

impl RestartCustody {
    pub(super) fn register(
        coordinator: &OwnershipCoordinator,
        authority: Option<Arc<Authority>>,
        agent_id: &AgentId,
        incumbent: ActiveOpLease,
        server_now_ms: i64,
        enforce_execution_deadline: bool,
    ) -> Result<Self, &'static str> {
        if let Some(auth) = &authority {
            if !auth.is_current()
                || auth.token.agent_id != *agent_id
                || auth.token.instance_id != incumbent.owner_member
            {
                return Err("authority_revoked");
            }
        }
        if server_now_ms >= incumbent.lease_until_ms {
            return Err("lease_expired");
        }
        let tracked = coordinator
            .track_lifecycle_lease(LifecycleLeaseClaim {
                resource: LifecycleResource::Agent,
                resource_id: agent_id.to_string(),
                status: AgentStatus::Restarting.as_str().to_owned(),
                lease: incumbent.clone(),
            })
            .map_err(|_| "custody_lost")?;
        Ok(Self {
            tracked,
            authority,
            latest_lease: Mutex::new(incumbent.clone()),
            initial_lease: incumbent,
            clock_sample: tokio::time::Instant::now(),
            server_now_ms,
            enforce_execution_deadline,
        })
    }

    pub(super) fn now_ms(&self) -> i64 {
        let elapsed = i64::try_from(self.clock_sample.elapsed().as_millis()).unwrap_or(i64::MAX);
        self.server_now_ms.saturating_add(elapsed)
    }

    pub(super) fn remaining_deadline_ms(&self) -> i64 {
        self.initial_lease
            .deadline_at_ms
            .saturating_sub(self.now_ms())
    }

    pub(super) fn initial_expiry_ms(&self) -> i64 {
        self.initial_lease.lease_until_ms
    }

    pub(super) fn latest_lease(&self) -> ActiveOpLease {
        if let Some(claim) = self.tracked.subscribe().borrow().as_ref() {
            if claim.status == AgentStatus::Restarting.as_str()
                && claim.lease.renews(&self.initial_lease)
            {
                let mut latest = self.latest_lease.lock().unwrap();
                if claim.lease.lease_until_ms >= latest.lease_until_ms {
                    *latest = claim.lease.clone();
                }
            }
        }
        self.latest_lease.lock().unwrap().clone()
    }

    pub(super) fn verify_live(&self) -> Result<ActiveOpLease, CustodyStop> {
        let now = self.now_ms();
        let last_expiry_ms = self.latest_lease.lock().unwrap().lease_until_ms;
        if let Some(auth) = &self.authority {
            if !auth.is_current() {
                return Err(CustodyStop::CustodyLost {
                    reason: "authority_revoked",
                    old_expiry_ms: last_expiry_ms,
                    now_ms: now,
                });
            }
        }
        let observed = self.tracked.subscribe().borrow().clone();
        let Some(claim) = observed else {
            return Err(
                if self.enforce_execution_deadline && now >= self.initial_lease.deadline_at_ms {
                    CustodyStop::DeadlineExceeded {
                        old_expiry_ms: last_expiry_ms,
                        now_ms: now,
                    }
                } else {
                    CustodyStop::CustodyLost {
                        reason: "custody_lost",
                        old_expiry_ms: last_expiry_ms,
                        now_ms: now,
                    }
                },
            );
        };
        if claim.status != AgentStatus::Restarting.as_str()
            || !claim.lease.renews(&self.initial_lease)
        {
            return Err(CustodyStop::CustodyLost {
                reason: "custody_lost",
                old_expiry_ms: last_expiry_ms,
                now_ms: now,
            });
        }
        {
            let mut latest = self.latest_lease.lock().unwrap();
            if claim.lease.lease_until_ms >= latest.lease_until_ms {
                *latest = claim.lease.clone();
            }
        }
        if self.enforce_execution_deadline && now >= self.initial_lease.deadline_at_ms {
            return Err(CustodyStop::DeadlineExceeded {
                old_expiry_ms: claim.lease.lease_until_ms,
                now_ms: now,
            });
        }
        if now >= claim.lease.lease_until_ms {
            return Err(CustodyStop::LeaseExpired {
                old_expiry_ms: claim.lease.lease_until_ms,
                now_ms: now,
            });
        }
        Ok(claim.lease)
    }

    pub(super) async fn run_guarded<T, E>(
        &self,
        open_timeout: Duration,
        trace: &RestartTrace,
        effect: impl Future<Output = Result<T, E>>,
    ) -> Result<Result<T, E>, CustodyStop> {
        self.verify_live()?;
        if open_timeout.is_zero() {
            return Err(CustodyStop::OpenTimeout {
                old_expiry_ms: self.latest_lease().lease_until_ms,
                now_ms: self.now_ms(),
            });
        }
        let open_deadline = tokio::time::Instant::now() + open_timeout;
        let outcome = tokio::select! {
            biased;
            stop = self.wait_for_stop(open_deadline, trace) => Err(stop),
            result = effect => Ok(result),
        }?;
        if outcome.is_ok() {
            self.verify_live()?;
        }
        Ok(outcome)
    }

    async fn wait_for_stop(
        &self,
        open_deadline: tokio::time::Instant,
        trace: &RestartTrace,
    ) -> CustodyStop {
        let mut watch = self.tracked.subscribe();
        let mut last_expiry_ms = self.latest_lease.lock().unwrap().lease_until_ms;
        loop {
            if let Some(auth) = &self.authority {
                if !auth.is_current() {
                    return CustodyStop::CustodyLost {
                        reason: "authority_revoked",
                        old_expiry_ms: last_expiry_ms,
                        now_ms: self.now_ms(),
                    };
                }
            }
            let current = watch.borrow_and_update().clone();
            let now = self.now_ms();
            let Some(claim) = current else {
                return if self.enforce_execution_deadline
                    && now >= self.initial_lease.deadline_at_ms
                {
                    CustodyStop::DeadlineExceeded {
                        old_expiry_ms: last_expiry_ms,
                        now_ms: now,
                    }
                } else {
                    CustodyStop::CustodyLost {
                        reason: "custody_lost",
                        old_expiry_ms: last_expiry_ms,
                        now_ms: now,
                    }
                };
            };
            if claim.status != AgentStatus::Restarting.as_str()
                || !claim.lease.renews(&self.initial_lease)
            {
                return CustodyStop::CustodyLost {
                    reason: "custody_lost",
                    old_expiry_ms: last_expiry_ms,
                    now_ms: now,
                };
            }
            if claim.lease.lease_until_ms > last_expiry_ms {
                let old_expiry = last_expiry_ms;
                last_expiry_ms = claim.lease.lease_until_ms;
                *self.latest_lease.lock().unwrap() = claim.lease;
                trace.lease_renewed(
                    old_expiry,
                    last_expiry_ms,
                    self.initial_lease.deadline_at_ms.saturating_sub(now),
                );
            }
            if self.enforce_execution_deadline && now >= self.initial_lease.deadline_at_ms {
                return CustodyStop::DeadlineExceeded {
                    old_expiry_ms: last_expiry_ms,
                    now_ms: now,
                };
            }
            if now >= last_expiry_ms {
                return CustodyStop::LeaseExpired {
                    old_expiry_ms: last_expiry_ms,
                    now_ms: now,
                };
            }
            let instant_now = tokio::time::Instant::now();
            if instant_now >= open_deadline {
                return CustodyStop::OpenTimeout {
                    old_expiry_ms: last_expiry_ms,
                    now_ms: now,
                };
            }
            let cutoff_ms = if self.enforce_execution_deadline {
                last_expiry_ms.min(self.initial_lease.deadline_at_ms)
            } else {
                last_expiry_ms
            };
            let remaining_ms = u64::try_from(cutoff_ms.saturating_sub(now)).unwrap_or_default();
            let sleep_until =
                (instant_now + Duration::from_millis(remaining_ms)).min(open_deadline);
            tokio::select! {
                biased;
                () = authority_revoked(&self.authority) => {
                    return CustodyStop::CustodyLost {
                        reason: "authority_revoked",
                        old_expiry_ms: last_expiry_ms,
                        now_ms: self.now_ms(),
                    };
                }
                changed = watch.changed() => {
                    if changed.is_err() {
                        let now = self.now_ms();
                        return if self.enforce_execution_deadline
                            && now >= self.initial_lease.deadline_at_ms
                        {
                            CustodyStop::DeadlineExceeded {
                                old_expiry_ms: last_expiry_ms,
                                now_ms: now,
                            }
                        } else {
                            CustodyStop::CustodyLost {
                                reason: "custody_lost",
                                old_expiry_ms: last_expiry_ms,
                                now_ms: now,
                            }
                        };
                    }
                }
                () = tokio::time::sleep_until(sleep_until) => {}
            }
        }
    }
}

async fn authority_revoked(authority: &Option<Arc<Authority>>) {
    match authority {
        Some(auth) => auth.revoked().await,
        None => std::future::pending().await,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RestartDisposition {
    StaleFence {
        reason: &'static str,
    },
    Superseded {
        reason: &'static str,
    },
    Retry {
        reason: &'static str,
        delay: Duration,
    },
    IdentityRefused {
        reason: &'static str,
    },
}

pub(super) fn bounded_retry_delay(base_ms: u64, remaining_deadline_ms: i64) -> Duration {
    let clamped = base_ms.clamp(MIN_RETRY_WAKE_MS, MAX_RETRY_WAKE_MS);
    let remaining = u64::try_from(remaining_deadline_ms.max(0))
        .unwrap_or_default()
        .max(MIN_RETRY_WAKE_MS);
    Duration::from_millis(clamped.min(remaining))
}

pub(super) fn classify_adapter_error(
    error: &AdapterError,
    remaining_deadline_ms: i64,
) -> RestartDisposition {
    match error {
        AdapterError::StaleFence { .. } => RestartDisposition::StaleFence {
            reason: "stale_fence",
        },
        AdapterError::AccessRevoked => RestartDisposition::Superseded {
            reason: "access_revoked",
        },
        AdapterError::OperationIdentityConflict(_)
        | AdapterError::Rejected(_)
        | AdapterError::InitializeWorkspaceDiscarded(_)
        | AdapterError::AdmittedSandboxSpecDrift
        | AdapterError::NativePoolConfigurationDrift
        | AdapterError::NativePoolBindingUidMismatch
        | AdapterError::NativePoolTargetWatermarkDrift
        | AdapterError::NativePoolTargetSuperseded
        | AdapterError::NativePoolDrainUnrecordedClaim
        | AdapterError::NativePoolDrainAttachedMember
        | AdapterError::SkillUpgradeRefused(_) => RestartDisposition::IdentityRefused {
            reason: "identity_refused",
        },
        AdapterError::Unsupported(_) => RestartDisposition::IdentityRefused {
            reason: "runtime_unsupported",
        },
        AdapterError::RuntimeContractMismatch(_) => RestartDisposition::IdentityRefused {
            reason: "runtime_contract_mismatch",
        },
        AdapterError::Unavailable(_)
        | AdapterError::InputAuthorityUnavailable(_)
        | AdapterError::PromptNotWritten(_) => RestartDisposition::Retry {
            reason: "transport_unavailable",
            delay: bounded_retry_delay(DEFAULT_TRANSIENT_RETRY_MS, remaining_deadline_ms),
        },
        AdapterError::RuntimeCapacity(_) | AdapterError::AtCapacity(_) => {
            RestartDisposition::Retry {
                reason: "runtime_capacity",
                delay: bounded_retry_delay(HOLD_RETRY_MS, remaining_deadline_ms),
            }
        }
        AdapterError::RuntimeLedgerHold(_) => RestartDisposition::Retry {
            reason: "runtime_ledger_hold",
            delay: bounded_retry_delay(HOLD_RETRY_MS, remaining_deadline_ms),
        },
        AdapterError::RuntimeStartupHold(_) => RestartDisposition::Retry {
            reason: "runtime_startup_hold",
            delay: bounded_retry_delay(HOLD_RETRY_MS, remaining_deadline_ms),
        },
        _ => RestartDisposition::Retry {
            reason: "runtime_transient",
            delay: bounded_retry_delay(DEFAULT_TRANSIENT_RETRY_MS, remaining_deadline_ms),
        },
    }
}

pub(super) fn is_unknown_commit(error: &SandboxStoreError) -> bool {
    match error {
        SandboxStoreError::Unavailable(detail) => {
            detail == crate::store::agent_worker_transaction::startup_transaction::UNKNOWN_COMMIT
                || detail.contains("is unconfirmed")
                || detail.contains("commit remained unknown")
                || detail.contains("commit outcome unknown")
                || detail.contains("UnknownTransactionCommitResult")
        }
        _ => false,
    }
}

pub(super) fn classify_store_error(error: &SandboxStoreError) -> (&'static str, &'static str) {
    if is_unknown_commit(error) {
        return ("unknown_commit", "unknown_commit");
    }
    match error {
        SandboxStoreError::Unavailable(_) => ("store_error", "store_unavailable"),
        SandboxStoreError::Conflict | SandboxStoreError::SequenceConflict => {
            ("store_error", "store_conflict")
        }
        SandboxStoreError::Corrupt(_) | SandboxStoreError::InvalidTransaction(_) => {
            ("store_error", "store_corrupt")
        }
        _ => ("store_error", "store_rejected"),
    }
}

#[cfg(test)]
#[path = "restart_custody_tests.rs"]
mod tests;

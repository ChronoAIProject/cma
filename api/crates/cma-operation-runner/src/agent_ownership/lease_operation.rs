use super::{remaining_ns, MaintenancePolicy, OwnershipLease, OwnershipToken, Settlement, STORE_DEADLINE_MS};
use crate::ownership::lease_span_is_live;
use cma_sandbox_domain::{
    ownership::{Membership, OwnershipError},
    placement::AgentPlacementTarget,
};
use cma_types::AgentId;
use std::{
    future::Future,
    sync::{atomic::AtomicBool, Arc, OnceLock},
    time::Duration,
};
use tokio::{task::JoinHandle, time::Instant};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lease_operation_spec.rs");

/// The ownership operations used by a retained lease-write task.
pub trait LeaseStore: Send + Sync {
    fn membership(&self) -> impl Future<Output = Result<Membership, OwnershipError>> + Send;
    fn placement_target(
        &self,
        agent: &AgentId,
    ) -> impl Future<Output = Result<Option<AgentPlacementTarget>, OwnershipError>> + Send;
    fn has_parent_placement(&self) -> bool;
    fn acquire(
        &self,
        agent: &AgentId,
        instance: &str,
    ) -> impl Future<Output = Result<Option<OwnershipLease>, OwnershipError>> + Send;
    fn acquire_target(
        &self,
        target: &AgentPlacementTarget,
        instance: &str,
    ) -> impl Future<Output = Result<Option<OwnershipLease>, OwnershipError>> + Send;
    fn renew_for_custody(
        &self,
        token: &OwnershipToken,
    ) -> impl Future<Output = Result<Option<OwnershipLease>, OwnershipError>> + Send;
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaseWriteKind<Sample> {
    Acquisition(Sample),
    Renewal,
}

/// The observed result of a write that was admitted and polled.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LeaseWriteReceipt<Lease, Sample> {
    Acquired {
        sample: Sample,
        lease: Option<Lease>,
    },
    Renewed(Lease),
    RenewalNotAdmitted,
    NotIssued(OwnershipError),
    RenewalRefused(OwnershipError),
    Uncertain(OwnershipError),
    TimedOut,
}

// Rule — A timeout or an unavailable reply retains possible custody. Other acquisition errors prove no write, and other renewal errors prove refusal. Keep successful receipts and distinguish a renewal that never entered the store.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_write_receipt_result(kind, observed, result)))]
pub fn lease_write_receipt<Lease, Sample>(
    kind: LeaseWriteKind<Sample>,
    observed: Option<Result<Option<Lease>, OwnershipError>>,
) -> LeaseWriteReceipt<Lease, Sample> {
    match observed {
        None => LeaseWriteReceipt::TimedOut,
        Some(Ok(lease)) => match (kind, lease) {
            (LeaseWriteKind::Acquisition(sample), lease) => {
                LeaseWriteReceipt::Acquired { sample, lease }
            }
            (LeaseWriteKind::Renewal, Some(lease)) => LeaseWriteReceipt::Renewed(lease),
            (LeaseWriteKind::Renewal, None) => LeaseWriteReceipt::RenewalNotAdmitted,
        },
        Some(Err(error @ OwnershipError::Unavailable(_))) => LeaseWriteReceipt::Uncertain(error),
        Some(Err(error)) => match kind {
            LeaseWriteKind::Acquisition(_) => LeaseWriteReceipt::NotIssued(error),
            LeaseWriteKind::Renewal => LeaseWriteReceipt::RenewalRefused(error),
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeasePlacementEvidence<'a> {
    Found {
        requested: &'a str,
        observed: &'a str,
    },
    Missing {
        parent_placement_available: bool,
    },
}

// Rule — Accept discovered placement only for the exact Agent. When the placement is absent, permit legacy acquisition only when the store has no parent placement support.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_placement_result(evidence, result)))]
pub fn lease_placement_allows_acquisition(evidence: LeasePlacementEvidence<'_>) -> bool {
    match evidence {
        LeasePlacementEvidence::Found {
            requested,
            observed,
        } => requested == observed,
        LeasePlacementEvidence::Missing {
            parent_placement_available,
        } => !parent_placement_available,
    }
}

// Rule — A published result or a finished task closes the running state. A busy task lock leaves the task running until one of those facts is known.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_task_running_result(result_present, task_finished, result)))]
pub fn lease_task_is_running(result_present: bool, task_finished: Option<bool>) -> bool {
    !result_present && task_finished != Some(true)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaseTaskLoss {
    AbortedBeforeReceipt,
    TerminatedWithoutReceipt,
}

// Rule — A lost task's receipt remains uncertain. Distinguish caller-requested abort from unexpected termination.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_task_loss_result(abort_requested, result)))]
pub fn lease_task_loss(abort_requested: bool) -> LeaseTaskLoss {
    if abort_requested {
        LeaseTaskLoss::AbortedBeforeReceipt
    } else {
        LeaseTaskLoss::TerminatedWithoutReceipt
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone)]
pub enum LeaseWriteOutcome<Clock, Lease, Token> {
    Acquired {
        started: Clock,
        now_ms: i64,
        lease: Option<Lease>,
    },
    ReconciledAcquisition(Option<Token>),
    Renewed(Lease),
    RenewalRefused(OwnershipError),
    NotIssued(OwnershipError),
    Uncertain(OwnershipError),
}

pub type WriteOutcome = LeaseWriteOutcome<Instant, OwnershipLease, OwnershipToken>;

// Rule — Only an uncertain acquisition receipt needs an authoritative owner read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures acquisition_needs_reconciliation_result(outcome, result)))]
pub fn acquisition_needs_reconciliation<Clock, Lease, Token>(
    outcome: &LeaseWriteOutcome<Clock, Lease, Token>,
) -> bool {
    matches!(outcome, LeaseWriteOutcome::Uncertain(_))
}

/// The exact ownership receipt and the change it permits to the pending slot.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AcquisitionSettlement<Clock, Lease, Token> {
    Granted { started: Clock, now_ms: i64, lease: Lease },
    Reconciled(Token),
    NoOwner { remove_slot: bool },
    NotIssued { error: OwnershipError, remove_slot: bool },
    Uncertain(OwnershipError),
    WrongOperation,
}

// Rule — Carry the exact grant or reconciliation. Clear a settled empty acquisition and remove only the slot whose existing custody is absent or already settled.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures acquisition_settlement_result(outcome, retained, receiver, result)))]
pub fn acquisition_settlement<Clock, Lease, Token>(
    outcome: LeaseWriteOutcome<Clock, Lease, Token>,
    retained: bool,
    receiver: Option<Settlement>,
) -> AcquisitionSettlement<Clock, Lease, Token> {
    match outcome {
        LeaseWriteOutcome::Acquired { started, now_ms, lease: Some(lease) } => {
            AcquisitionSettlement::Granted { started, now_ms, lease }
        }
        LeaseWriteOutcome::ReconciledAcquisition(Some(token)) => AcquisitionSettlement::Reconciled(token),
        LeaseWriteOutcome::Acquired { lease: None, .. }
        | LeaseWriteOutcome::ReconciledAcquisition(None) => AcquisitionSettlement::NoOwner {
            remove_slot: !retained || receiver.is_some(),
        },
        LeaseWriteOutcome::NotIssued(error) => AcquisitionSettlement::NotIssued {
            error,
            remove_slot: !retained,
        },
        LeaseWriteOutcome::Uncertain(error) => AcquisitionSettlement::Uncertain(error),
        LeaseWriteOutcome::Renewed(_) | LeaseWriteOutcome::RenewalRefused(_) => {
            AcquisitionSettlement::WrongOperation
        }
    }
}

/// The next effect or final disposition for a write that was never issued.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum UnissuedAcquisition {
    SampleDraining,
    IgnoreDraining,
    LogContained,
    ReturnError,
}

// Rule — Ask for the drain flag only for a nonpublishing stale acquisition. Contain only an unavailable error under the containment policy.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unissued_acquisition_result(error, policy, may_publish, draining, result)))]
pub fn unissued_acquisition(
    error: &OwnershipError,
    policy: MaintenancePolicy,
    may_publish: bool,
    draining: Option<bool>,
) -> UnissuedAcquisition {
    match error {
        OwnershipError::Stale if !may_publish => match draining {
            None => UnissuedAcquisition::SampleDraining,
            Some(true) => UnissuedAcquisition::IgnoreDraining,
            Some(false) => UnissuedAcquisition::ReturnError,
        },
        OwnershipError::Unavailable(_) if matches!(policy, MaintenancePolicy::ContainFailures) => {
            UnissuedAcquisition::LogContained
        }
        _ => UnissuedAcquisition::ReturnError,
    }
}

// Rule — Only a superseded receiver reports a successor epoch. Keep the exact epoch from the settlement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settled_acquisition_epoch_result(receiver, result)))]
pub fn settled_acquisition_epoch(receiver: Option<Settlement>) -> Option<u64> {
    match receiver {
        Some(Settlement::Superseded { newer_epoch }) => Some(newer_epoch),
        _ => None,
    }
}

// Rule — Only an attached and unsettled receiver can be superseded, by the exact acquired epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures supersede_acquisition_receiver_result(receiver, epoch, result)))]
pub fn supersede_acquisition_receiver(
    receiver: Option<Option<Settlement>>,
    epoch: u64,
) -> Option<Settlement> {
    match receiver {
        Some(None) => Some(Settlement::Superseded { newer_epoch: epoch }),
        _ => None,
    }
}

/// Evidence that can displace an older authority after validation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReplacementAcquisition<'a, Clock, Lease, Token> {
    Granted {
        started: &'a Clock,
        now_ms: i64,
        lease: &'a Lease,
    },
    Reconciled(&'a Token),
}

// Rule — Only a granted lease or a reconciled token can displace an older authority. Preserve its exact evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replacement_acquisition_result(outcome, result)))]
pub fn replacement_acquisition<Clock, Lease, Token>(
    outcome: &LeaseWriteOutcome<Clock, Lease, Token>,
) -> Option<ReplacementAcquisition<'_, Clock, Lease, Token>> {
    match outcome {
        LeaseWriteOutcome::Acquired {
            started,
            now_ms,
            lease: Some(lease),
        } => Some(ReplacementAcquisition::Granted {
            started,
            now_ms: *now_ms,
            lease,
        }),
        LeaseWriteOutcome::ReconciledAcquisition(Some(token)) => {
            Some(ReplacementAcquisition::Reconciled(token))
        }
        _ => None,
    }
}

/// The coordinator slot or exact authority owns the actual store task and its
/// result. A timed-out or cancelled waiter cannot drop either one.
pub struct LeaseWrite {
    task: tokio::sync::Mutex<JoinHandle<()>>,
    result: Arc<OnceLock<WriteOutcome>>,
    target: Option<Arc<OnceLock<AgentPlacementTarget>>>,
    pub acquisition_wait_timed_out: AtomicBool,
}

pub const OPERATION_LIMIT: Duration = Duration::from_secs(23);

impl LeaseWrite {
    // formal: blocked — Preserve the Tokio samples, store awaits and retained task while applying lease_span_is_live, lease_placement_allows_acquisition and lease_write_receipt. | lease_acquisition_resolves_placement_before_issuing_a_write
    pub fn acquisition(
        store: Arc<impl LeaseStore + ?Sized + 'static>,
        agent: AgentId,
        instance: String,
        expected: Option<AgentPlacementTarget>,
    ) -> Arc<Self> {
        let started = Instant::now();
        let target = Arc::new(OnceLock::new());
        if let Some(expected) = expected {
            let _ = target.set(expected);
        }
        let resolved = target.clone();
        Self::spawn(Some(target), async move {
            let now = Instant::now();
            if !lease_span_is_live(remaining_ns(started + OPERATION_LIMIT, now)) {
                return WriteOutcome::NotIssued(unresolved());
            }
            let membership = match bounded(store.membership()).await {
                Ok(membership) => membership,
                Err(error) => return WriteOutcome::NotIssued(error),
            };
            if let Err(error) = membership.require_compatible() {
                return WriteOutcome::NotIssued(error);
            }
            if resolved.get().is_none() {
                match bounded(store.placement_target(&agent)).await {
                    Ok(Some(target)) => {
                        if !lease_placement_allows_acquisition(LeasePlacementEvidence::Found {
                            requested: agent.as_str(),
                            observed: target.agent_id.as_str(),
                        }) {
                            return WriteOutcome::NotIssued(OwnershipError::Stale);
                        }
                        let _ = resolved.set(target);
                    }
                    Ok(None)
                        if lease_placement_allows_acquisition(
                            LeasePlacementEvidence::Missing {
                                parent_placement_available: store.has_parent_placement(),
                            },
                        ) => {}
                    Ok(None) => return WriteOutcome::NotIssued(OwnershipError::Stale),
                    Err(error) => return WriteOutcome::NotIssued(error),
                }
            }
            let now = Instant::now();
            if !lease_span_is_live(remaining_ns(started + OPERATION_LIMIT, now)) {
                return WriteOutcome::NotIssued(unresolved());
            }
            let attempt = async {
                match resolved.get() {
                    Some(target) => store.acquire_target(target, &instance).await,
                    None => store.acquire(&agent, &instance).await,
                }
            };
            apply_receipt(lease_write_receipt(
                LeaseWriteKind::Acquisition((started, membership.now_ms)),
                tokio::time::timeout_at(started + OPERATION_LIMIT, attempt)
                    .await
                    .ok(),
            ))
        })
    }

    // formal: blocked — Pass the exact token to the async store and apply lease_write_receipt through renewal_with. | admitted_write_receipts_keep_uncertainty_and_refusal_distinct
    pub fn renewal(
        store: Arc<impl LeaseStore + ?Sized + 'static>,
        token: OwnershipToken,
    ) -> Arc<Self> {
        Self::renewal_with(async move { store.renew_for_custody(&token).await })
    }

    // formal: blocked — Keep the Tokio deadline and task and apply lease_span_is_live and lease_write_receipt. | admitted_write_receipts_keep_uncertainty_and_refusal_distinct
    pub fn renewal_with(
        write: impl std::future::Future<Output = Result<Option<OwnershipLease>, OwnershipError>>
            + Send
            + 'static,
    ) -> Arc<Self> {
        let until = Instant::now() + OPERATION_LIMIT;
        Self::spawn(None, async move {
            if !lease_span_is_live(remaining_ns(until, Instant::now())) {
                return WriteOutcome::NotIssued(unresolved());
            }
            apply_receipt(lease_write_receipt(
                LeaseWriteKind::Renewal,
                tokio::time::timeout_at(until, write).await.ok(),
            ))
        })
    }

    // formal: no decision — Spawn the supplied Tokio operation and publish its exact receipt before exit.
    fn spawn(
        target: Option<Arc<OnceLock<AgentPlacementTarget>>>,
        operation: impl std::future::Future<Output = WriteOutcome> + Send + 'static,
    ) -> Arc<Self> {
        let result = Arc::new(OnceLock::new());
        let completed = result.clone();
        let task = tokio::spawn(async move {
            // Publish before the task finishes, even if every waiter has gone.
            let _ = completed.set(operation.await);
        });
        Arc::new(Self {
            task: tokio::sync::Mutex::new(task),
            result,
            target,
            acquisition_wait_timed_out: AtomicBool::new(false),
        })
    }

    // formal: no decision — Read the target already stored in the OnceLock, when present.
    pub fn placement_target(&self) -> Option<&AgentPlacementTarget> {
        self.target.as_deref().and_then(OnceLock::get)
    }

    // formal: no decision — Copy the result published by the exact task.
    pub fn completed(&self) -> Option<WriteOutcome> {
        self.result.get().cloned()
    }

    // A terminated task with no result still needs its ordinary settlement.
    // formal: blocked — Project the OnceLock result and try the Tokio task lock before applying lease_task_is_running. | lease_task_state_keeps_unobserved_completion_distinct
    pub fn running(&self) -> bool {
        let result_present = self.result.get().is_some();
        let finished = if result_present {
            None
        } else {
            self.task.try_lock().ok().map(|task| task.is_finished())
        };
        lease_task_is_running(result_present, finished)
    }

    // formal: blocked — Read the retained task result and apply lease_span_is_live before awaiting the Tokio handle. | admitted_write_receipts_keep_uncertainty_and_refusal_distinct
    pub async fn join_until(&self, until: Instant) -> Result<WriteOutcome, OwnershipError> {
        if let Some(result) = self.completed() {
            return Ok(result);
        }
        if !lease_span_is_live(remaining_ns(until, Instant::now())) {
            return Err(unresolved());
        }
        self.finish_until(until, false).await
    }

    // formal: blocked — Request the Tokio task abort and use lease_task_loss through finish_until if the receipt is absent. | lease_join_preserves_pending_and_aborted_custody
    pub async fn abort_until(&self, until: Instant) -> Result<(), OwnershipError> {
        self.finish_until(until, true).await.map(|_| ())
    }

    // formal: blocked — Hold the Tokio join lock and retain its result, using lease_task_loss if no receipt is ever published. | lease_join_preserves_pending_and_aborted_custody
    async fn finish_until(
        &self,
        until: Instant,
        abort: bool,
    ) -> Result<WriteOutcome, OwnershipError> {
        let mut task = tokio::time::timeout_at(until, self.task.lock())
            .await
            .map_err(|_| unresolved())?;
        if let Some(result) = self.completed() {
            return Ok(result);
        }
        if abort {
            task.abort();
        }
        let joined = tokio::time::timeout_at(until, &mut *task)
            .await
            .map_err(|_| unresolved())?;
        Ok(self
            .result
            .get_or_init(|| {
                debug_assert!(joined.is_err());
                let error = match lease_task_loss(abort) {
                    LeaseTaskLoss::AbortedBeforeReceipt => unresolved(),
                    LeaseTaskLoss::TerminatedWithoutReceipt => {
                        OwnershipError::Invalid("owned lease operation terminated".into())
                    }
                };
                WriteOutcome::Uncertain(error)
            })
            .clone())
    }
}

impl Drop for LeaseWrite {
    // formal: no decision — Abort the owned Tokio task when its last handle is dropped.
    fn drop(&mut self) {
        self.task.get_mut().abort();
    }
}

// Rule — Keep the exact observed acquisition, renewal or refusal. An unadmitted renewal was not issued. A timed-out write remains uncertain.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures applied_lease_receipt_result(receipt, result)))]
pub fn apply_receipt<Clock, Lease, Token>(
    receipt: LeaseWriteReceipt<Lease, (Clock, i64)>,
) -> LeaseWriteOutcome<Clock, Lease, Token> {
    match receipt {
        LeaseWriteReceipt::Acquired {
            sample: (started, now_ms),
            lease,
        } => LeaseWriteOutcome::Acquired {
            started,
            now_ms,
            lease,
        },
        LeaseWriteReceipt::Renewed(lease) => LeaseWriteOutcome::Renewed(lease),
        LeaseWriteReceipt::RenewalNotAdmitted => {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { reveal_strlit("renewal admission deadline exceeded"); }
            LeaseWriteOutcome::NotIssued(OwnershipError::Unavailable(
                "renewal admission deadline exceeded".to_owned(),
            ))
        }
        LeaseWriteReceipt::NotIssued(error) => LeaseWriteOutcome::NotIssued(error),
        LeaseWriteReceipt::RenewalRefused(error) => LeaseWriteOutcome::RenewalRefused(error),
        LeaseWriteReceipt::Uncertain(error) => LeaseWriteOutcome::Uncertain(error),
        LeaseWriteReceipt::TimedOut => LeaseWriteOutcome::Uncertain(unresolved()),
    }
}

// formal: core — Poll the operation within the fixed Tokio timeout and forward the exact completed result or elapsed observation. | agent_ownership::lease_operation::bounded_store_reply
pub async fn bounded<T>(
    operation: impl Future<Output = Result<T, OwnershipError>>,
) -> Result<T, OwnershipError> {
    let observed = tokio::time::timeout(Duration::from_millis(STORE_DEADLINE_MS), operation).await;
    bounded_store_reply(observed.ok())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const STORE_DEADLINE_MESSAGE: &str = "ownership operation exceeded its deadline";

// Rule — Preserve the exact completed store result. Only Tokio expiry replaces it with the fixed deadline error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bounded_store_reply_result(observed, result)))]
pub fn bounded_store_reply<T>(
    observed: Option<Result<T, OwnershipError>>,
) -> Result<T, OwnershipError> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { reveal_strlit("ownership operation exceeded its deadline"); }
    match observed {
        Some(completed) => completed,
        None => Err(OwnershipError::Unavailable(STORE_DEADLINE_MESSAGE.to_owned())),
    }
}

// formal: no decision — Construct the fixed store-deadline error.
pub fn deadline_exceeded() -> OwnershipError {
    OwnershipError::Unavailable(STORE_DEADLINE_MESSAGE.to_owned())
}

/// Projection — Construct the unavailable error with the fixed unresolved-write message.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unresolved_write_error_result(result)))]
pub fn unresolved() -> OwnershipError {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { reveal_strlit("admitted lease write remains unresolved"); }
    OwnershipError::Unavailable("admitted lease write remains unresolved".to_owned())
}

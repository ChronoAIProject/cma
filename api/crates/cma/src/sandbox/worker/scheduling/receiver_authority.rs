use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use layer2_core::agent_ownership::{ScopedCandidate, WorkScope};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::SandboxId;
use layer3_adapter::hosted::with_acknowledged_sandbox_owner;
use layer3_adapter::wire::v4::RuntimeIdentity;
use layer3_adapter::{RetainedStartupPolicyPredecessor, RuntimeHandle};
use tokio::time::{sleep_until, Instant};

use super::{placement_accepts, RegisteredSandboxOperations, ScopedSandboxClaim};
use crate::agent_manager::shard_router::DispatchRouting;
use crate::agent_manager::takeover::{ConfirmedSandboxReceiver, SandboxOperationAuthority};
use crate::sandbox::worker::execution::{persisted_sandbox_status, SandboxOperationEffects};
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, PhaseBError, QuiescenceTarget, RollbackCause, TimeoutPersistence,
};
use crate::sandbox::worker::SandboxReceiverCustody;
use crate::store::MongoSandboxStore;

fn authorizes_operation(claim: &OperationContext, authority: &SandboxOperationAuthority) -> bool {
    match authority {
        SandboxOperationAuthority::Receiver(receiver) => {
            let owner = &receiver.acknowledgement.owner;
            claim.owner_epoch > 0
                && owner.validate().is_ok()
                && !receiver.handle.0.is_empty()
                && owner.epoch == claim.owner_epoch
                && owner.instance_id == claim.lease.owner_member
                && owner.runtime.sandbox_id == claim.sandbox_id.as_str()
                && Instant::now() < receiver.valid_until
        }
        SandboxOperationAuthority::UndispatchedCreate { valid_until } => {
            claim.lease.op_kind == MajorOpKind::ProvisionSandbox
                && matches!(
                    claim.quiescence_target,
                    QuiescenceTarget::Allocation {
                        claim: None,
                        controller: None,
                        ..
                    }
                )
                && Instant::now() < *valid_until
        }
    }
}

pub(in crate::sandbox::worker) struct SandboxDispatchAuthority {
    proof: DispatchProof,
    scope: ReceiverScope,
}

enum DispatchProof {
    Receiver(SandboxOperationAuthority),
    StoppedProvider { valid_until: Instant },
}

#[derive(Clone)]
struct ReceiverScope {
    routing: DispatchRouting,
    candidate: ScopedCandidate<SandboxId>,
    store: Arc<MongoSandboxStore>,
    custody: Arc<dyn SandboxReceiverCustody>,
    stopped: Option<(OperationContext, RetainedStartupPolicyPredecessor)>,
}

tokio::task_local! {
    static RECEIVER_SCOPE: ReceiverScope;
}

impl ReceiverScope {
    fn accepts_placement(&self) -> bool {
        placement_accepts(&self.routing, &self.candidate)
    }

    async fn confirm_receiver(
        &self,
        claim: &OperationContext,
        handle: &RuntimeHandle,
        identity: &RuntimeIdentity,
    ) -> Result<Option<ConfirmedSandboxReceiver>, SandboxStoreError> {
        let Some(view) = self.routing.snapshot(Instant::now()) else {
            return Ok(None);
        };
        let Some(scope) = view
            .work_scope()
            .filter(|scope| scope.accepts(&self.candidate))
        else {
            return Ok(None);
        };
        if claim.sandbox_id != self.candidate.id
            || claim.lease.owner_member != scope.member_instance_id
        {
            return Ok(None);
        }
        let Some(committed) = self
            .store
            .read_admitted_sandbox_operation(&claim.sandbox_id, self.candidate.shard_id)
            .await?
        else {
            return Ok(None);
        };
        let mut expected = claim.clone();
        expected.lease.lease_until_ms = committed.lease.lease_until_ms;
        if committed != expected || !self.accepts_placement() {
            return Ok(None);
        }
        let Some(authority) = self.custody.confirm_operation(&scope, &committed).await? else {
            return Ok(None);
        };
        if !authorizes_operation(&committed, &authority) {
            return Ok(None);
        }
        let SandboxOperationAuthority::Receiver(receiver) = authority else {
            return Ok(None);
        };
        if receiver.handle != *handle || receiver.acknowledgement.owner.runtime != *identity {
            return Ok(None);
        }
        let status = persisted_sandbox_status(committed.lease.op_kind)?;
        let phases = self.store.sandbox_phases(status.as_str());
        let valid = matches!(
            phases.confirm_claim(&committed).await?,
            Confirmed::Applied(()) | Confirmed::Replayed(())
        ) && self.accepts_placement();
        Ok(valid.then_some(receiver))
    }
}

pub(in crate::sandbox) fn stopped_sandbox_provider(
    claim: &OperationContext,
) -> Option<RetainedStartupPolicyPredecessor> {
    RECEIVER_SCOPE
        .try_with(|scope| {
            let (expected, proof) = scope.stopped.as_ref()?;
            let mut expected = expected.clone();
            expected.lease.lease_until_ms = claim.lease.lease_until_ms;
            (expected == *claim && scope.accepts_placement()).then(|| proof.clone())
        })
        .ok()
        .flatten()
}

/// Obtain current authority for a known boot immediately before a slotless send.
/// Provisioning can replace the boot during the enclosing operation.
pub(in crate::sandbox) async fn with_confirmed_sandbox_receiver<F: Future>(
    claim: &OperationContext,
    handle: &RuntimeHandle,
    identity: &RuntimeIdentity,
    effect: F,
) -> Result<Option<F::Output>, SandboxStoreError> {
    let Ok(scope) = RECEIVER_SCOPE.try_with(Clone::clone) else {
        #[cfg(test)]
        return Ok(Some(effect.await));
        #[cfg(not(test))]
        return Ok(None);
    };
    let Some(receiver) = scope.confirm_receiver(claim, handle, identity).await? else {
        return Ok(None);
    };
    Ok(run_until(
        receiver.valid_until,
        with_acknowledged_sandbox_owner(handle, &receiver.acknowledgement, effect),
    )
    .await)
}

impl SandboxDispatchAuthority {
    pub(in crate::sandbox::worker) async fn run<F: Future>(&self, effect: F) -> Option<F::Output> {
        if !self.scope.accepts_placement() {
            return None;
        }
        let effect = RECEIVER_SCOPE.scope(self.scope.clone(), effect);
        match &self.proof {
            DispatchProof::Receiver(SandboxOperationAuthority::Receiver(receiver)) => {
                let effect = with_acknowledged_sandbox_owner(
                    &receiver.handle,
                    &receiver.acknowledgement,
                    effect,
                );
                run_until(receiver.valid_until, effect).await
            }
            DispatchProof::Receiver(SandboxOperationAuthority::UndispatchedCreate {
                valid_until,
            })
            | DispatchProof::StoppedProvider { valid_until } => {
                run_until(*valid_until, effect).await
            }
        }
    }
}

async fn run_until<F: Future>(valid_until: Instant, effect: F) -> Option<F::Output> {
    if Instant::now() >= valid_until {
        return None;
    }
    tokio::select! {
        biased;
        () = sleep_until(valid_until) => None,
        output = effect => Some(output),
    }
}

impl<E: SandboxOperationEffects> RegisteredSandboxOperations<E> {
    pub(super) async fn claim_operation(
        &self,
        routing: &DispatchRouting,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<SandboxId>,
    ) -> Result<Option<ScopedSandboxClaim>, SandboxStoreError> {
        if candidate.id != candidate.sandbox_id || !scope.accepts(candidate) {
            return Ok(None);
        }
        let Some(incumbent) = self
            .store
            .read_admitted_sandbox_operation(&candidate.id, candidate.shard_id)
            .await?
        else {
            return Ok(None);
        };
        if incumbent.owner_epoch == 0
            || incumbent.lease.op_kind == MajorOpKind::RetireSandbox
            || !self.effects.supports_operation(incumbent.lease.op_kind)
        {
            return Ok(None);
        }
        let phases = self
            .store
            .sandbox_phases(persisted_sandbox_status(incumbent.lease.op_kind)?.as_str());
        let available = incumbent.lease.lease_until_ms <= phases.server_time_ms().await?;
        let current_member = incumbent.lease.owner_member == scope.member_instance_id;
        if (!available && !current_member) || !placement_accepts(routing, candidate) {
            return Ok(None);
        }
        let mut claim = if available {
            let epoch = if current_member {
                incumbent.owner_epoch
            } else {
                incumbent.owner_epoch.checked_add(1).ok_or(
                    SandboxStoreError::InvalidTransaction("receiver owner epoch is exhausted"),
                )?
            };
            match phases
                .claim_expired_operation(&incumbent, scope.member_instance_id, epoch)
                .await?
            {
                Confirmed::Applied(claim) | Confirmed::Replayed(claim) => claim,
                Confirmed::StaleFence | Confirmed::Superseded => return Ok(None),
            }
        } else {
            incumbent
        };
        // The receiver cannot grant an Executing lease past its deadline.
        if claim.lease.phase == OpExecPhase::Executing
            && claim.lease.deadline_at_ms <= phases.server_time_ms().await?
        {
            if !placement_accepts(routing, candidate)
                || !matches!(
                    phases
                        .mark_fencing_rollback(&claim, Some(RollbackCause::Deadline))
                        .await?,
                    Confirmed::Applied(_) | Confirmed::Replayed(_)
                )
            {
                return Ok(None);
            }
            claim.lease.phase = OpExecPhase::FencingRollback;
            let persisted = self
                .store
                .read_admitted_sandbox_operation(&claim.sandbox_id, candidate.shard_id)
                .await?;
            if persisted.as_ref() != Some(&claim) {
                return Ok(None);
            }
        }
        if !matches!(
            phases.confirm_claim(&claim).await?,
            Confirmed::Applied(()) | Confirmed::Replayed(())
        ) || !placement_accepts(routing, candidate)
        {
            return Ok(None);
        }
        let stopped = if matches!(
            claim.lease.op_kind,
            MajorOpKind::ReviveSandbox | MajorOpKind::UpdateSandboxImage
        ) {
            let sampled = Instant::now();
            let current_ms = phases.server_time_ms().await?;
            let until_ms = match claim.lease.phase {
                OpExecPhase::Executing => {
                    claim.lease.lease_until_ms.min(claim.lease.deadline_at_ms)
                }
                OpExecPhase::FencingRollback => claim.lease.lease_until_ms,
            };
            let remaining = u64::try_from(until_ms.saturating_sub(current_ms)).unwrap_or_default();
            let Some(until) = sampled.checked_add(Duration::from_millis(remaining)) else {
                return Ok(None);
            };
            if !placement_accepts(routing, candidate) || Instant::now() >= until {
                return Ok(None);
            }
            match self.effects.prove_stopped_source(&claim).await {
                Ok(proof) => proof.map(|proof| (until, proof)),
                Err(PhaseBError::CustodyLost | PhaseBError::RetryAfter(_)) => return Ok(None),
                Err(PhaseBError::Fatal) => {
                    return Err(SandboxStoreError::Unavailable(
                        "retained provider evidence could not be qualified".into(),
                    ));
                }
            }
        } else {
            None
        };
        let (proof, stopped) = match stopped {
            Some((valid_until, predecessor)) if Instant::now() < valid_until => (
                DispatchProof::StoppedProvider { valid_until },
                Some((claim.clone(), predecessor)),
            ),
            Some(_) => return Ok(None),
            None => {
                if !placement_accepts(routing, candidate) {
                    return Ok(None);
                }
                let Some(authority) = self.custody.confirm_operation(scope, &claim).await? else {
                    return Ok(None);
                };
                if !authorizes_operation(&claim, &authority) {
                    return Ok(None);
                }
                (DispatchProof::Receiver(authority), None)
            }
        };
        if !matches!(
            phases.confirm_claim(&claim).await?,
            Confirmed::Applied(()) | Confirmed::Replayed(())
        ) || !placement_accepts(routing, candidate)
        {
            return Ok(None);
        }
        Ok(Some(ScopedSandboxClaim {
            context: claim,
            authority: Some(SandboxDispatchAuthority {
                proof,
                scope: ReceiverScope {
                    routing: routing.clone(),
                    candidate: candidate.clone(),
                    store: self.store.clone(),
                    custody: self.custody.clone(),
                    stopped,
                },
            }),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn expired_effect_authority_never_polls_runtime_io() {
        let expired = run_until(Instant::now(), async {
            panic!("runtime effect polled after expiry");
        })
        .await;
        assert_eq!(expired, None::<()>);
    }

    #[tokio::test(start_paused = true)]
    async fn in_flight_effect_is_dropped_when_authority_expires() {
        let started = Instant::now();
        let valid_until = started + Duration::from_secs(1);
        let output = run_until(valid_until, async {
            tokio::time::sleep(Duration::from_secs(2)).await;
        })
        .await;
        assert_eq!(output, None);
        assert_eq!(Instant::now(), valid_until);
    }
}

use std::future::{poll_fn, Future};
use std::sync::Arc;
use std::task::Poll;

use layer2_core::agent_ownership::ScopedCandidate;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::SandboxId;
use layer3_adapter::hosted::with_acknowledged_sandbox_owner;
use layer3_adapter::wire::v4::RuntimeIdentity;
use layer3_adapter::{RetainedStartupPolicyPredecessor, RuntimeHandle};
use tokio::time::{sleep_until, Instant};

use crate::agent_manager::shard_router::DispatchRouting;
use crate::agent_manager::takeover::{ConfirmedSandboxReceiver, SandboxOperationAuthority};
use crate::sandbox::worker::execution::persisted_sandbox_status;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, PhaseBError, QuiescenceTarget, TimeoutPersistence,
};
use crate::sandbox::worker::SandboxReceiverCustody;
use crate::store::MongoSandboxStore;

mod acquire;
mod provider_replay;
pub(in crate::sandbox) use provider_replay::{
    image_update_replay_permit, pause_suspend_replay_permit, revive_resume_replay_permit,
};
use provider_replay::{read_provider_replay, ProviderReplay};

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
                && (claim.lease.op_kind != MajorOpKind::PauseSandbox
                    || matches!(
                        &claim.quiescence_target,
                        QuiescenceTarget::RetainedRuntime { runtime_id, boot_id, home_identity }
                            if receiver.handle.as_str() == runtime_id
                                && owner.runtime.generation == claim.runtime_generation
                                && &owner.runtime.boot_id == boot_id
                                && &owner.runtime.home_identity == home_identity
                    ))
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
    enter_before: Instant,
    entry_witness: Option<&'static str>,
    scope: ReceiverScope,
}

#[derive(Clone)]
struct ReceiverScope {
    routing: DispatchRouting,
    candidate: ScopedCandidate<SandboxId>,
    claim: OperationContext,
    store: Arc<MongoSandboxStore>,
    custody: Arc<dyn SandboxReceiverCustody>,
    stopped: Option<RetainedStartupPolicyPredecessor>,
    provider_replay: Option<ProviderReplay>,
}

tokio::task_local! {
    static RECEIVER_SCOPE: ReceiverScope;
}

impl ReceiverScope {
    fn placement_deadline(&self) -> Option<Instant> {
        let view = self.routing.snapshot(Instant::now())?;
        view.work_scope()
            .filter(|scope| scope.accepts(&self.candidate))?;
        Some(view.valid_until())
    }

    fn accepts_placement(&self) -> bool {
        self.placement_deadline().is_some()
    }

    fn accepts_claim(&self, claim: &OperationContext) -> bool {
        let mut expected = self.claim.clone();
        expected.lease.lease_until_ms = claim.lease.lease_until_ms;
        expected == *claim && self.accepts_placement()
    }

    async fn confirm_receiver(
        &self,
        claim: &OperationContext,
        handle: &RuntimeHandle,
        identity: &RuntimeIdentity,
    ) -> Result<Option<(ConfirmedSandboxReceiver, OperationContext)>, SandboxStoreError> {
        if !self.accepts_claim(claim) {
            return Ok(None);
        }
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
        Ok(valid.then_some((receiver, committed)))
    }
}

pub(in crate::sandbox) fn require_sandbox_provider_placement(
    claim: &OperationContext,
) -> Result<(), PhaseBError> {
    if RECEIVER_SCOPE
        .try_with(|scope| scope.accepts_claim(claim))
        .unwrap_or(false)
    {
        return Ok(());
    }
    Err(PhaseBError::CustodyLost)
}

pub(in crate::sandbox) fn stopped_sandbox_provider(
    claim: &OperationContext,
) -> Result<Option<RetainedStartupPolicyPredecessor>, PhaseBError> {
    require_sandbox_provider_placement(claim)?;
    RECEIVER_SCOPE
        .try_with(|scope| scope.stopped.clone())
        .map_err(|_| PhaseBError::CustodyLost)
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
        return Ok(None);
    };
    let Some((receiver, committed)) = scope.confirm_receiver(claim, handle, identity).await? else {
        return Ok(None);
    };
    Ok(send_while_authorized(
        receiver.valid_until,
        || scope.accepts_claim(&committed),
        || scope.custody.dispatch_confirmed(&committed),
        with_acknowledged_sandbox_owner(handle, &receiver.acknowledgement, effect),
    )
    .await)
}

async fn send_while_authorized<F: Future>(
    valid_until: Instant,
    accepts_placement: impl FnOnce() -> bool,
    accepted: impl FnOnce(),
    effect: F,
) -> Option<F::Output> {
    run_until(valid_until, async {
        if !accepts_placement() || Instant::now() >= valid_until {
            return None;
        }
        accepted();
        Some(effect.await)
    })
    .await
    .flatten()
}

impl SandboxDispatchAuthority {
    pub(in crate::sandbox::worker) async fn run<F: Future>(&self, effect: F) -> Option<F::Output> {
        if Instant::now() >= self.enter_before {
            return None;
        }
        let effect = async {
            if Instant::now() >= self.enter_before {
                return None;
            }
            if let Some(event) = self.entry_witness {
                crate::sandbox::scoped_sandbox_effects::trace_dispatch(&self.scope.claim, event);
            }
            Some(effect.await)
        };
        while_placed(
            || self.scope.placement_deadline(),
            RECEIVER_SCOPE.scope(self.scope.clone(), effect),
        )
        .await
        .flatten()
    }
}

#[cfg(test)]
pub(in crate::sandbox) async fn with_fixture_receiver_scope<F: Future>(
    store: Arc<MongoSandboxStore>,
    claim: &OperationContext,
    routing: DispatchRouting,
    custody: Arc<dyn SandboxReceiverCustody>,
    stopped: Option<RetainedStartupPolicyPredecessor>,
    effect: F,
) -> Result<Option<F::Output>, SandboxStoreError> {
    let Some(view) = routing.snapshot(Instant::now()) else {
        return Ok(None);
    };
    let Some(scope) = view.work_scope() else {
        return Ok(None);
    };
    if scope.member_instance_id != claim.lease.owner_member {
        return Ok(None);
    }
    let provider_replay = read_provider_replay(&store, claim).await?;
    let authority = SandboxDispatchAuthority {
        enter_before: view.valid_until(),
        entry_witness: None,
        scope: ReceiverScope {
            routing,
            candidate: ScopedCandidate {
                id: claim.sandbox_id.clone(),
                sandbox_id: claim.sandbox_id.clone(),
                shard_id: layer2_core::sandbox_shard_id(claim.sandbox_id.as_str()),
                placement_revision: scope.placement_revision,
            },
            claim: claim.clone(),
            store,
            custody,
            stopped,
            provider_replay,
        },
    };
    Ok(authority.run(effect).await)
}

async fn while_placed<F: Future>(
    placement_deadline: impl Fn() -> Option<Instant>,
    effect: F,
) -> Option<F::Output> {
    let mut effect = std::pin::pin!(effect);
    let mut expiry = std::pin::pin!(sleep_until(Instant::now()));
    poll_fn(|cx| loop {
        let Some(deadline) = placement_deadline().filter(|until| Instant::now() < *until) else {
            return Poll::Ready(None);
        };
        if expiry.deadline() != deadline {
            expiry.as_mut().reset(deadline);
        }
        if expiry.as_mut().poll(cx).is_pending() {
            return effect.as_mut().poll(cx).map(Some);
        }
    })
    .await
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::worker::fenced_timeout::OperationResource;
    use layer2_core::sandbox::lifecycle::ActiveOpLease;
    use std::cell::Cell;
    use std::time::Duration;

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

    #[tokio::test]
    async fn missing_receiver_scope_leaves_the_send_unpolled() {
        let ctx = OperationContext {
            sandbox_id: SandboxId("fixture-sandbox".into()),
            resource: OperationResource::Sandbox,
            lease: ActiveOpLease::successor(
                None,
                "fixture-operation".into(),
                MajorOpKind::ProvisionSandbox,
                "fixture-member".into(),
                1,
            )
            .unwrap(),
            owner_epoch: 1,
            runtime_generation: 1,
            attempt: 0,
            quiescence_target: QuiescenceTarget::Allocation {
                allocation_id: "fixture-allocation".into(),
                claim: None,
                controller: None,
            },
        };
        let identity = RuntimeIdentity {
            sandbox_id: ctx.sandbox_id.to_string(),
            generation: 1,
            home_identity: "a".repeat(43),
            boot_id: "fixture-boot".into(),
        };
        let result = with_confirmed_sandbox_receiver(
            &ctx,
            &RuntimeHandle::new("fixture-runtime"),
            &identity,
            async { panic!("send polled without receiver scope") },
        )
        .await
        .unwrap();
        assert_eq!(result, None::<()>);
    }

    #[tokio::test]
    async fn withdrawn_placement_stops_provider_work_after_a_pending_poll() {
        let owns_shard = Cell::new(true);
        let deadline = Instant::now() + Duration::from_secs(10);
        let output = while_placed(|| owns_shard.get().then_some(deadline), async {
            owns_shard.set(false);
            tokio::task::yield_now().await;
            panic!("provider mutation polled after placement withdrawal");
        })
        .await;
        assert_eq!(output, None::<()>);
    }

    #[tokio::test(start_paused = true)]
    async fn refused_receiver_send_emits_no_dispatch_witness() {
        let now = Instant::now();
        for (expires, placed) in [(now, true), (now + Duration::from_secs(1), false)] {
            let output = send_while_authorized(
                expires,
                || placed,
                || panic!("refused receiver emitted an acceptance witness"),
                async { panic!("refused receiver polled its effect") },
            )
            .await;
            assert_eq!(output, None::<()>);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn provider_verification_and_fresh_send_outlive_the_first_receiver_grant() {
        let started = Instant::now();
        let expiration = started + Duration::from_secs(1);
        let result = run_until(
            started + Duration::from_secs(10),
            while_placed(|| Some(started + Duration::from_secs(10)), async {
                tokio::time::sleep_until(expiration + Duration::from_secs(1)).await;
                let fresh_grant_expiry = Instant::now() + Duration::from_secs(2);
                run_until(fresh_grant_expiry, async {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    42_u8
                })
                .await
            }),
        )
        .await;
        assert_eq!(result, Some(Some(Some(42))));
        assert!(Instant::now() > expiration);
    }

    #[tokio::test(start_paused = true)]
    async fn placement_renewal_keeps_the_same_provider_future_pending() {
        let started = Instant::now();
        let deadline = Cell::new(started + Duration::from_secs(2));
        let calls = Cell::new(0);
        let (result, ()) = tokio::join!(
            while_placed(|| Some(deadline.get()), async {
                calls.set(calls.get() + 1);
                tokio::time::sleep_until(started + Duration::from_secs(3)).await;
                Instant::now()
            },),
            async {
                tokio::time::sleep_until(started + Duration::from_secs(1)).await;
                deadline.set(started + Duration::from_secs(5));
            },
        );
        assert_eq!(result, Some(started + Duration::from_secs(3)));
        assert_eq!(calls.get(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn provider_future_stops_at_expiry_or_a_changed_placement_revision() {
        use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};

        for renew_with_new_revision in [false, true] {
            let id = SandboxId("fixture-sandbox".into());
            let shard = layer2_core::sandbox_shard_id(id.as_str());
            let candidate = ScopedCandidate {
                id: id.clone(),
                sandbox_id: id,
                shard_id: shard,
                placement_revision: 1,
            };
            let started = Instant::now();
            let initial = started + Duration::from_secs(2);
            let placement = Cell::new((1, initial));
            let (result, ()) = tokio::join!(
                while_placed(
                    || {
                        let (placement_revision, deadline) = placement.get();
                        let buckets = [shard];
                        let scope = WorkScope {
                            member_instance_id: "fixture-member",
                            protocol: PROTOCOL_VERSION,
                            buckets: &buckets,
                            placement_revision,
                        };
                        scope.accepts(&candidate).then_some(deadline)
                    },
                    async {
                        tokio::time::sleep_until(started + Duration::from_secs(3)).await;
                        panic!("provider mutation proceeded without its original placement");
                    },
                ),
                async {
                    if renew_with_new_revision {
                        tokio::time::sleep_until(started + Duration::from_secs(1)).await;
                        placement.set((2, started + Duration::from_secs(5)));
                    }
                },
            );
            assert_eq!(result, None::<()>);
            assert_eq!(Instant::now(), initial);
        }
    }
}

use std::time::Duration;

use cma_operation_runner::receiver::{
    cached_receiver_has_headroom, cached_receiver_matches, receiver_placement_renewal,
    receiver_window_live, CachedReceiver, ReceiverIdentity, ReceiverPlacementRenewal,
};
use layer3_adapter::wire::v4::RuntimeIdentity;
use layer3_adapter::RuntimeHandle;
use tokio::time::Instant;

use super::{
    acquire::renews_operation, persisted_sandbox_status, Confirmed, MajorOpKind, MongoSandboxStore,
    OpExecPhase, OperationContext, ReceiverScope,
};
use crate::agent_manager::takeover::ConfirmedSandboxReceiver;
use crate::store::OwnedLeaseRenewal;
use layer2_core::sandbox::store::SandboxStoreError;

const RENEWAL_GRANT_MIN_REMAINING: Duration =
    Duration::from_millis(layer3_adapter::owner_protocol::SANDBOX_RECEIVER_LEASE_MS + 1_000);

pub(super) async fn resolve_server_clock(
    store: &MongoSandboxStore,
    status: &'static str,
    clock: &mut Option<(i64, Instant)>,
) -> Result<(i64, Instant), SandboxStoreError> {
    if let Some(sampled) = *clock {
        return Ok(sampled);
    }
    let sampled_at = Instant::now();
    let now_ms = store.sandbox_phases(status).server_time_ms().await?;
    *clock = Some((now_ms, sampled_at));
    Ok((now_ms, sampled_at))
}

impl ReceiverScope {
    // formal: core — Sample the live placement and normalize the remaining duration. | receiver::receiver_placement_renewal
    fn renewal_placement(&self) -> ReceiverPlacementRenewal<Instant> {
        let placement = self.placement_deadline().map(|until| {
            (
                until,
                until.saturating_duration_since(Instant::now()).as_nanos(),
            )
        });
        receiver_placement_renewal(placement, RENEWAL_GRANT_MIN_REMAINING.as_nanos())
    }

    // formal: core — Guard the previous deadline, then execute the placement renewal plan. | receiver::receiver_placement_renewal
    pub(super) async fn ensure_renewal_placement(&self, previous: Instant) -> Option<Instant> {
        if Instant::now() >= previous {
            return None;
        }
        match self.renewal_placement() {
            ReceiverPlacementRenewal::Missing => None,
            ReceiverPlacementRenewal::Keep(until) => Some(until),
            ReceiverPlacementRenewal::Refresh => {
                self.routing
                    .refresh_placement_view(RENEWAL_GRANT_MIN_REMAINING)
                    .await;
                self.placement_deadline()
                    .filter(|_| Instant::now() < previous)
            }
        }
    }

    // formal: core — Refresh durable custody and execute any placement refresh it still needs. | receiver::receiver_placement_renewal
    pub(super) async fn refresh_renewal_grant(&self, committed: &OperationContext) {
        if let Ok(status) = persisted_sandbox_status(committed.lease.op_kind) {
            let phases = self.store.sandbox_phases(status.as_str());
            let _ = phases.renew_owned_operation_lease(committed).await;
        }
        if matches!(self.renewal_placement(), ReceiverPlacementRenewal::Refresh) {
            self.routing
                .refresh_placement_view(RENEWAL_GRANT_MIN_REMAINING)
                .await;
        }
    }

    /// Reobserve the exact operation after both stream checkouts, including
    /// when stopped-source proof or replay bypassed the earlier refresh.
    pub(super) async fn refresh_revive_acquisition(
        &self,
        claim: &OperationContext,
    ) -> Result<Option<OperationContext>, SandboxStoreError> {
        if !cma_sandbox_ops::revive_acquisition::admits_late_revive_acquisition(
            claim.lease.op_kind == MajorOpKind::ReviveSandbox,
            claim.lease.phase == OpExecPhase::Executing,
            claim.sandbox_id.as_str(),
            self.candidate.id.as_str(),
        ) {
            return Ok(None);
        }
        let receiver_ms = i64::try_from(layer3_adapter::owner_protocol::SANDBOX_RECEIVER_LEASE_MS)
            .expect("receiver lease fits signed server time");
        let target_ms = i64::try_from(RENEWAL_GRANT_MIN_REMAINING.as_millis())
            .expect("receiver refresh horizon fits signed server time");
        for may_refresh in [true, false] {
            if !self.accepts_placement() {
                return Ok(None);
            }
            let sampled = Instant::now();
            let Some((committed, server_ms, Some(_))) =
                self.store.receiver_operation_observation(claim).await?
            else {
                return Ok(None);
            };
            if !renews_operation(&committed, claim) {
                return Ok(None);
            }
            let Some(placement) = self.placement_deadline() else {
                return Ok(None);
            };
            let elapsed_ms = i64::try_from(sampled.elapsed().as_millis()).unwrap_or(i64::MAX);
            let clock_ms = server_ms.saturating_add(elapsed_ms);
            let hard_ms = committed.lease.deadline_at_ms.saturating_sub(clock_ms);
            let operation_ms = committed.lease.lease_until_ms.saturating_sub(clock_ms);
            let placement_ms = i64::try_from(
                placement
                    .saturating_duration_since(Instant::now())
                    .as_millis(),
            )
            .unwrap_or(i64::MAX);
            use cma_sandbox_ops::revive_acquisition::{plan_late_revive_grant, ReviveGrantAction};
            match plan_late_revive_grant(
                hard_ms,
                operation_ms,
                placement_ms,
                receiver_ms,
                target_ms,
                may_refresh,
            ) {
                ReviveGrantAction::Refuse => return Ok(None),
                ReviveGrantAction::Admit => return Ok(Some(committed)),
                ReviveGrantAction::Refresh {
                    operation,
                    placement,
                } => {
                    if operation {
                        let status = persisted_sandbox_status(committed.lease.op_kind)?;
                        let phases = self.store.sandbox_phases(status.as_str());
                        match phases.renew_owned_operation_lease(&committed).await? {
                            OwnedLeaseRenewal::Renewed(_) | OwnedLeaseRenewal::AtDeadline => {}
                            OwnedLeaseRenewal::Mismatch => return Ok(None),
                        }
                    }
                    if placement {
                        self.routing
                            .refresh_placement_view(RENEWAL_GRANT_MIN_REMAINING)
                            .await;
                    }
                }
            }
        }
        Ok(None)
    }

    // formal: core — Check the cached binding before taking the slot, then confirm the live lease and placement. | receiver::cached_receiver_matches
    pub(super) async fn take_initial_receiver(
        &self,
        committed: &OperationContext,
        handle: &RuntimeHandle,
        identity: &RuntimeIdentity,
    ) -> Result<Option<ConfirmedSandboxReceiver>, SandboxStoreError> {
        let candidate = {
            let mut slot = self.initial_receiver.lock().unwrap();
            let reusable = slot.as_ref().is_some_and(|receiver| {
                let owner = &receiver.acknowledgement.owner;
                cached_receiver_matches(
                    self.claim.owner_epoch,
                    committed.sandbox_id.as_str(),
                    self.candidate.id.as_str(),
                    CachedReceiver {
                        member: &committed.lease.owner_member,
                        epoch: committed.owner_epoch,
                        sandbox: &identity.sandbox_id,
                        generation: identity.generation,
                        identity: ReceiverIdentity {
                            runtime: handle.as_str(),
                            boot: &identity.boot_id,
                            home: &identity.home_identity,
                        },
                    },
                    CachedReceiver {
                        member: &owner.instance_id,
                        epoch: owner.epoch,
                        sandbox: &owner.runtime.sandbox_id,
                        generation: owner.runtime.generation,
                        identity: ReceiverIdentity {
                            runtime: receiver.handle.as_str(),
                            boot: &owner.runtime.boot_id,
                            home: &owner.runtime.home_identity,
                        },
                    },
                ) && cached_receiver_has_headroom(
                    receiver
                        .valid_until
                        .saturating_duration_since(Instant::now())
                        .as_nanos(),
                )
            });
            reusable.then(|| slot.take()).flatten()
        };
        let Some(receiver) = candidate else {
            return Ok(None);
        };
        let phases = self
            .store
            .sandbox_phases(persisted_sandbox_status(committed.lease.op_kind)?.as_str());
        let valid = matches!(
            phases.confirm_claim(committed).await?,
            Confirmed::Applied(()) | Confirmed::Replayed(())
        ) && self.accepts_placement()
            && receiver_window_live(
                receiver
                    .valid_until
                    .saturating_duration_since(Instant::now())
                    .as_nanos(),
            );
        Ok(valid.then_some(receiver))
    }
}

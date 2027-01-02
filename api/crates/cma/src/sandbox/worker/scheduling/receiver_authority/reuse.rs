use std::time::Duration;

use cma_operation_runner::receiver::{
    cached_receiver_has_headroom, cached_receiver_matches, receiver_placement_renewal,
    receiver_window_live, CachedReceiver, ReceiverIdentity, ReceiverPlacementRenewal,
};
use layer3_adapter::wire::v4::RuntimeIdentity;
use layer3_adapter::RuntimeHandle;
use tokio::time::Instant;

use super::{
    persisted_sandbox_status, MajorOpKind, MongoSandboxStore, OpExecPhase, OperationContext,
    ReceiverScope,
};
use crate::agent_manager::takeover::ConfirmedSandboxReceiver;
use cma_operation_runner::receiver_claim_rules::renewed_claim;
use cma_operation_runner::receiver_custody_rules::{
    kept_clock, late_revive_current, late_revive_times, ServerClock,
};
use layer2_core::sandbox::store::SandboxStoreError;

const RENEWAL_GRANT_MIN_REMAINING: Duration =
    Duration::from_millis(layer3_adapter::owner_protocol::SANDBOX_RECEIVER_LEASE_MS + 1_000);

// formal: blocked — Read the server clock once for one receipt and date it with the local clock before the read. | Async Store and Tokio clock | Decided by cma_operation_runner::receiver_custody_rules::kept_clock. | sandbox::worker::scheduling::receiver_authority::tests::renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody
pub(super) async fn resolve_server_clock(
    store: &MongoSandboxStore,
    status: &'static str,
    clock: &mut Option<(i64, Instant)>,
) -> Result<(i64, Instant), SandboxStoreError> {
    match kept_clock(*clock) {
        ServerClock::Keep(sampled) => return Ok(sampled),
        ServerClock::Read => {}
    }
    let sampled_at = Instant::now();
    let now_ms = store.sandbox_phases(status).server_time_ms().await?;
    *clock = Some((now_ms, sampled_at));
    Ok((now_ms, sampled_at))
}

impl ReceiverScope {
    // formal: blocked — Preserve the current placement deadline or refresh a short one while the previous receiver still lives. | Tokio clock and async placement | Read the placement only after the original receiver clock, reread placement after a refresh, and sample the old receiver again only when placement remains. | sandbox::worker::scheduling::receiver_authority::tests::renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody
    pub(super) async fn ensure_renewal_placement(&self, previous: Instant) -> Option<Instant> {
        if !receiver_window_live(
            previous
                .saturating_duration_since(Instant::now())
                .as_nanos(),
        ) {
            return None;
        }
        let placement = self.placement_deadline().map(|until| {
            (
                until,
                until.saturating_duration_since(Instant::now()).as_nanos(),
            )
        });
        match receiver_placement_renewal(placement, RENEWAL_GRANT_MIN_REMAINING.as_nanos()) {
            ReceiverPlacementRenewal::Missing => None,
            ReceiverPlacementRenewal::Keep(until) => Some(until),
            ReceiverPlacementRenewal::Refresh => {
                self.routing
                    .refresh_placement_view(RENEWAL_GRANT_MIN_REMAINING)
                    .await;
                self.placement_deadline().filter(|_| {
                    receiver_window_live(
                        previous
                            .saturating_duration_since(Instant::now())
                            .as_nanos(),
                    )
                })
            }
        }
    }

    // formal: blocked — Refresh the current numbered lease, then any short placement grant. | Async Store and placement clock | Read the current operation status first; an absent placement does not sample the clock or refresh. | sandbox::worker::scheduling::receiver_authority::tests::renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody
    pub(super) async fn refresh_renewal_grant(&self, committed: &OperationContext) {
        if let Ok(status) = persisted_sandbox_status(committed.lease.op_kind) {
            let phases = self.store.sandbox_phases(status.as_str());
            let _ = phases.renew_owned_operation_lease(committed).await;
        }
        let placement = self.placement_deadline().map(|until| {
            (
                until,
                until.saturating_duration_since(Instant::now()).as_nanos(),
            )
        });
        if matches!(
            receiver_placement_renewal(placement, RENEWAL_GRANT_MIN_REMAINING.as_nanos()),
            ReceiverPlacementRenewal::Refresh
        ) {
            self.routing
                .refresh_placement_view(RENEWAL_GRANT_MIN_REMAINING)
                .await;
        }
    }

    /// Reobserve the exact operation after both stream checkouts, including
    /// when stopped-source proof or replay bypassed the earlier refresh.
    // formal: blocked — Read the committed operation again and refresh a short lease or placement once. | Async Store, placement and Tokio clock | Decided by cma_sandbox_ops::revive_acquisition::admits_late_revive_acquisition, cma_operation_runner::receiver_custody_rules::late_revive_current, cma_operation_runner::receiver_custody_rules::late_revive_times, cma_sandbox_ops::revive_acquisition::plan_late_revive_grant and cma_operation_runner::receiver_claim_rules::renewed_claim. | sandbox::worker::scheduling::receiver_authority::tests::late_revive_acquisition_refreshes_the_committed_operation_under_its_hard_stop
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
            let Some((committed, server_ms, stored)) =
                self.store.receiver_operation_observation(claim).await?
            else {
                return Ok(None);
            };
            let Some(placement) = late_revive_current(
                stored.is_some(),
                committed.renews_receiver_operation(claim),
                self.placement_deadline(),
            ) else {
                return Ok(None);
            };
            let times = late_revive_times(
                server_ms,
                sampled.elapsed().as_millis(),
                committed.lease.deadline_at_ms,
                committed.lease.lease_until_ms,
                placement
                    .saturating_duration_since(Instant::now())
                    .as_millis(),
            );
            use cma_sandbox_ops::revive_acquisition::{plan_late_revive_grant, ReviveGrantAction};
            match plan_late_revive_grant(
                times.hard,
                times.operation,
                times.placement,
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
                        let renewal = phases.renew_owned_operation_lease(&committed).await?;
                        if renewed_claim(renewal, Box::new(committed)).is_none() {
                            return Ok(None);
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

    // formal: blocked — Take one exact cached receiver with strictly sufficient headroom, then reconfirm the current operation and placement before reuse. | Locked cache, async Store and Tokio clock | Check the cached owner and runtime before reading its headroom; a consumed slot is never reinstated on refusal. | sandbox::worker::scheduling::receiver_authority::tests::renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody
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
                let requested = CachedReceiver {
                    member: &committed.lease.owner_member,
                    epoch: committed.owner_epoch,
                    sandbox: &identity.sandbox_id,
                    generation: identity.generation,
                    identity: ReceiverIdentity {
                        runtime: handle.as_str(),
                        boot: &identity.boot_id,
                        home: &identity.home_identity,
                    },
                };
                let cached = CachedReceiver {
                    member: &owner.instance_id,
                    epoch: owner.epoch,
                    sandbox: &owner.runtime.sandbox_id,
                    generation: owner.runtime.generation,
                    identity: ReceiverIdentity {
                        runtime: receiver.handle.as_str(),
                        boot: &owner.runtime.boot_id,
                        home: &owner.runtime.home_identity,
                    },
                };
                cached_receiver_matches(
                    self.claim.owner_epoch,
                    committed.sandbox_id.as_str(),
                    self.candidate.id.as_str(),
                    requested,
                    cached,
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
        let valid = phases.confirm_claim(committed).await?.confirms_retry()
            && self.accepts_placement()
            && receiver_window_live(
                receiver
                    .valid_until
                    .saturating_duration_since(Instant::now())
                    .as_nanos(),
            );
        Ok(valid.then_some(receiver))
    }
}

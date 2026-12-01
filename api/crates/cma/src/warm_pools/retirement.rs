//! Fence admission, recheck durable users, then drain only unused pool capacity.
use super::*;
use layer3_adapter::agent_sandbox::{
    NativePoolControl, NativePoolDrain, NativePoolDrainStatus, NativePoolRetirement,
};

pub(crate) enum RetirementScan {
    Ready {
        drain: NativePoolDrain,
        /// `true` when every surviving reference is an upgraded retained home
        /// eligible for pool/template definition deletion; `false` when a
        /// Sandbox still requires keeping definitions while allowing spare drain.
        definitions_removable: bool,
    },
    Blocked(PoolFailure),
    QuarantinedSandbox,
}

#[cfg(test)]
impl RetirementScan {
    pub(crate) fn into_drain(self) -> Option<NativePoolDrain> {
        match self {
            Self::Ready { drain, .. } => Some(drain),
            Self::Blocked(_) | Self::QuarantinedSandbox => None,
        }
    }
}

enum PreBarrier {
    Ready,
    QuarantineDeferred,
}

#[derive(Clone, Copy)]
pub(super) enum RetirementAttempt {
    Unacknowledged,
    Finished,
    QuarantineDeferred { revision: i64 },
}

enum RetirementOutcome {
    Removed,
    Drained,
    QuarantineDeferred,
}

impl NativeWarmPools {
    pub(super) async fn retire_claimed(
        &self,
        provider: &dyn NativePoolControl,
        target: PoolTarget,
    ) -> Result<RetirementAttempt, WarmPoolError> {
        let released = self.released_images();
        let image = if target.machine {
            // Removing the configured machine image does not grant an agent-only
            // release authority to retire desktop capacity.
            let Some((image, _)) = released.machine else {
                self.store
                    .finish_with_failure(&target, PoolFailure::retirement("no_selected_release", "The shared desktop lane has no selected release. Restore a verified desktop release before retiring its older pools."))
                    .await?;
                return Ok(RetirementAttempt::Finished);
            };
            image.uri
        } else {
            released.agent.uri
        };
        retire_claimed(
            self.store.as_ref(),
            provider,
            &image,
            target,
            self.pool_create_cutover_epoch,
        )
        .await
    }
}

pub(super) async fn retire_claimed(
    store: &dyn PoolTargetStore,
    provider: &dyn NativePoolControl,
    image: &str,
    mut target: PoolTarget,
    create_cutover_epoch: Option<uuid::Uuid>,
) -> Result<RetirementAttempt, WarmPoolError> {
    let result = tokio::time::timeout(Duration::from_secs(30), async {
        // When a target is already durably retiring without a recorded binding,
        // recover its original binding before scanning Sandboxes so a Sandbox
        // referencing that pool cannot wedge the drain scan on `target_unbound`.
        if target.retiring && target.binding.is_none() {
            if let Some(outcome) = resolve_unbound_retiring(
                store,
                provider,
                image,
                &mut target,
                create_cutover_epoch,
            )
            .await?
            {
                return Ok(outcome);
            }
        }
        // A saved pool request can still need its first Claim. A permanent
        // marker would refuse that admitted operation before it can resume.
        match pre_barrier_scan(store, provider, image, &mut target).await? {
            PreBarrier::Ready => (),
            PreBarrier::QuarantineDeferred => return Ok(RetirementOutcome::QuarantineDeferred),
        }
        target = store.begin_retirement(&target).await.map_err(|error| {
            failure::store_error(&target, "save_retirement_barrier", error, PoolFailure::retirement("retirement_barrier", "The durable retirement marker could not be written. Check the pool record and database availability."))
        })?;
        if target.binding.is_none() {
            if let Some(outcome) = resolve_unbound_retiring(
                store,
                provider,
                image,
                &mut target,
                create_cutover_epoch,
            )
            .await?
            {
                return Ok(outcome);
            }
        }
        let binding = target.binding.as_ref().ok_or(PoolFailure::retirement("missing_binding", "The pool binding is missing. Check the recorded target and its pool definitions."))?;
        provider.begin_retirement(binding).await.map_err(|error| {
            failure::provider_error(&target, "provider_barrier", &error, PoolFailure::retirement("provider_barrier", "The provider did not confirm the retirement barrier. Check the original pool and template identities and controller health."))
        })?;
        // Single post-barrier scan computes both definition-removal eligibility
        // and spare-drain evidence in one pass over `sandboxes`.
        let (drain, definitions_removable) = match store
            .scan_retirement_drain(&target, image)
            .await
            .map_err(|error| failure::store_error(&target, "scan_retirement", error, RETIREMENT_SCAN_FAILED))?
        {
            RetirementScan::Ready {
                drain,
                definitions_removable,
            } => (drain, definitions_removable),
            RetirementScan::Blocked(message) => return Err(message),
            RetirementScan::QuarantinedSandbox => return Err(
                PoolFailure::retirement("quarantined_sandbox", "A quarantined Sandbox prevents proving retirement ownership. Repair its retained record before retirement can resume."),
            ),
        };
        // retire_pool handles absent definitions idempotently, and only
        // succeeds after both definitions and all spare graphs are absent.
        if definitions_removable {
            debug_assert!(drain.claims.is_empty());
            match provider
                .retire_pool_outcome(binding, &drain.homes)
                .await
                .map_err(|error| failure::provider_error(&target, "definition_removal", &error, PoolFailure::retirement("definition_removal", "The provider could not verify or remove the retired definitions. Check the original pool, template, and retained Claims.")))?
            {
                NativePoolRetirement::Removed => {
                    return confirm_retirement(store, &target, store.remove_retired(&target).await)
                        .await;
                }
                NativePoolRetirement::PendingDeletion => {
                    // Foreground deletion is already in progress; do not fall
                    // through to request_spare_drain on a terminating pool and
                    // do not settle applied_revision before removal finishes.
                    tracing::debug!(
                        pool = %target.id,
                        revision = target.revision,
                        "waiting for native pool definition foreground deletion"
                    );
                    return Err(failure::DEFINITION_DELETION_PENDING);
                }
                NativePoolRetirement::PendingDrain => (),
            }
        } else {
            tracing::info!(
                target: "cma::warm_pools",
                pool = %target.id,
                machine = target.machine,
                reason = "sandbox_in_use",
                "native warm pool definition retirement deferred"
            );
        }
        // Settled retained homes can prevent definition deletion without
        // keeping spare capacity alive. Admission is fenced and all durable
        // allocation sources have been rechecked after the provider marker.
        // Both lanes use the UID-bound request. A provider that does not
        // implement guarded member deletion leaves the drain pending.
        match provider
            .request_spare_drain(binding, &drain)
            .await
            .map_err(|error| failure::provider_error(&target, "spare_drain", &error, PoolFailure::retirement("spare_drain", "The provider could not drain the spare members. Check the controller and the original member and Claim identities.")))?
        {
            NativePoolDrainStatus::Confirmed => Ok(RetirementOutcome::Drained),
            NativePoolDrainStatus::Pending => {
                tracing::debug!(pool = %target.id, revision = target.revision, "waiting for native spare drain confirmation");
                Err(failure::SPARE_DRAIN_PENDING)
            }
        }
    })
    .await;
    match result {
        Ok(Ok(RetirementOutcome::Removed)) => (),
        Ok(Ok(RetirementOutcome::Drained)) => store.finish(&target, true).await?,
        Ok(Ok(RetirementOutcome::QuarantineDeferred)) => {
            store.defer_quarantined_retirement(&target).await?;
            return Ok(RetirementAttempt::QuarantineDeferred {
                revision: target.revision,
            });
        }
        Ok(Err(message)) => store.finish_with_failure(&target, message).await?,
        Err(_) => {
            failure::report(&target, "retirement", "timeout", "timeout");
            store.finish_with_failure(
                &target,
                PoolFailure::retirement("timeout", "Native pool retirement timed out. Check database and controller latency while reconciliation retries."),
            ).await?;
        }
    }
    Ok(RetirementAttempt::Finished)
}

async fn pre_barrier_scan(
    store: &dyn PoolTargetStore,
    provider: &dyn NativePoolControl,
    image: &str,
    target: &mut PoolTarget,
) -> Result<PreBarrier, PoolFailure> {
    let first = store.scan_retirement_drain(target, image).await;
    // If an unbound non-retiring target fails ownership verification because a
    // Sandbox already references its live K8s pool, recover and persist the
    // immutable binding (without marking retiring) and recheck once.
    let should_recover_binding = target.binding.is_none()
        && match &first {
            Err(WarmPoolError::Conflict) => true,
            Ok(RetirementScan::Blocked(failure)) => failure.reason == "sandbox_unsettled",
            _ => false,
        };
    let scan = if should_recover_binding {
        match provider.recover_retirement_binding(&target.plan).await {
            Ok(Some(binding)) => {
                save_recovered_binding(store, target, binding).await?;
                store.scan_retirement_drain(target, image).await
            }
            Ok(None) => first,
            Err(error) => {
                let failure = binding_recovery_failure(target, &error);
                if failure.reason != "unverified_binding" {
                    return Err(failure);
                }
                first
            }
        }
    } else {
        first
    };
    match scan.map_err(|error| {
        failure::store_error(target, "scan_retirement", error, RETIREMENT_SCAN_FAILED)
    })? {
        RetirementScan::Ready { .. } => Ok(PreBarrier::Ready),
        RetirementScan::Blocked(message) => Err(message),
        RetirementScan::QuarantinedSandbox => Ok(PreBarrier::QuarantineDeferred),
    }
}

async fn resolve_unbound_retiring(
    store: &dyn PoolTargetStore,
    provider: &dyn NativePoolControl,
    image: &str,
    target: &mut PoolTarget,
    create_cutover_epoch: Option<uuid::Uuid>,
) -> Result<Option<RetirementOutcome>, PoolFailure> {
    // A missing inventory entry is not proof of absence. Look up the
    // exact definitions and graph after fencing new durable admissions.
    let mut fenced_epoch = None;
    if let Some(epoch) = create_cutover_epoch {
        if store.pool_creates_fenced(epoch).await.map_err(|error| {
            failure::store_error(target, "scan_retirement", error, RETIREMENT_SCAN_FAILED)
        })? {
            fenced_epoch = Some(epoch);
        }
    }
    let binding = provider
        .recover_retirement_binding(&target.plan)
        .await
        .map_err(|error| binding_recovery_failure(target, &error))?;
    let Some(binding) = binding else {
        let Some(epoch) = fenced_epoch else {
            return Err(PoolFailure::retirement(
                "unsettled_create",
                "An earlier provider create cannot be ruled out. Verify predecessor writers and their dispatched operations before enabling legacy retirement.",
            ));
        };
        match store
            .scan_retirement_drain(target, image)
            .await
            .map_err(|error| failure::store_error(target, "scan_retirement", error, RETIREMENT_SCAN_FAILED))?
        {
            RetirementScan::Ready { drain, .. }
                if drain.homes.is_empty() && drain.claims.is_empty() => {}
            _ => {
                return Err(PoolFailure::retirement(
                    "retained_allocation",
                    "A retained allocation prevents settling the unbound pool. Check its original allocation records.",
                ))
            }
        }
        return confirm_retirement(
            store,
            target,
            store.remove_unbound_retired(target, epoch).await,
        )
        .await
        .map(Some);
    };
    save_recovered_binding(store, target, binding).await?;
    Ok(None)
}

fn binding_recovery_failure(
    target: &PoolTarget,
    error: &layer3_adapter::AdapterError,
) -> PoolFailure {
    failure::provider_error(
        target,
        "recover_binding",
        error,
        PoolFailure::retirement(
            "unverified_binding",
            "The exact pool binding or its absence could not be verified. Check the original definitions and controller inventory.",
        ),
    )
}

async fn save_recovered_binding(
    store: &dyn PoolTargetStore,
    target: &mut PoolTarget,
    binding: NativePoolBinding,
) -> Result<(), PoolFailure> {
    store.bind(target, &binding).await.map_err(|error| {
        failure::store_error(
            target,
            "save_binding",
            error,
            PoolFailure::retirement("binding_write", "The pool binding could not be saved. Check the pool record and database availability."),
        )
    })?;
    target.binding = Some(binding);
    Ok(())
}

async fn confirm_retirement(
    store: &dyn PoolTargetStore,
    target: &PoolTarget,
    result: Result<(), WarmPoolError>,
) -> Result<RetirementOutcome, PoolFailure> {
    if let Err(error) = result {
        let message = PoolFailure::retirement("tombstone_write", "The durable retirement result could not be recorded. Check database availability and the pool record.");
        failure::store_error(target, "save_tombstone", error, message);
        let confirmed = store
            .find(&target.id)
            .await
            .ok()
            .flatten()
            .is_some_and(|row| {
                row.retired
                    && row.revision == target.revision
                    && row.binding == target.binding
                    && row.plan == target.plan
            });
        if !confirmed {
            return Err(message);
        }
    }
    Ok(RetirementOutcome::Removed)
}

const RETIREMENT_SCAN_FAILED: PoolFailure =
    PoolFailure::retirement("unverified_ownership", "The pool's retained ownership could not be verified. Check allocation records and database availability before retrying.");

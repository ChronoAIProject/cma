use super::*;

pub(super) async fn cold_home_recheck_deadline(
    store: &MongoSandboxStore,
    ctx: &OperationContext,
    parent: &Sandbox,
) -> Result<Option<Instant>, PhaseBError> {
    // Sample time before the read so the read's latency consumes the lease budget.
    let sampled_at = Instant::now();
    let now_ms = store
        .sandbox_phases("provisioning")
        .server_time_ms()
        .await
        .map_err(|_| retry(ctx))?;
    let current = store
        .read_executing_create(ctx)
        .await
        .map_err(|_| retry(ctx))?
        .ok_or(PhaseBError::CustodyLost)?;
    if current.runtime.is_some() || current.lifecycle.home != parent.lifecycle.home {
        return Err(retry(ctx));
    }
    let lease = current.operation_lease().ok_or(PhaseBError::CustodyLost)?;
    let remaining_ms = lease
        .lease_until_ms
        .min(lease.deadline_at_ms)
        .saturating_sub(now_ms);
    Ok(u64::try_from(remaining_ms)
        .ok()
        .and_then(|remaining| sampled_at.checked_add(Duration::from_millis(remaining))))
}

pub(super) async fn confirm_allocation_dispatch(
    store: &MongoSandboxStore,
    ctx: &OperationContext,
) -> Result<(), PhaseBError> {
    confirmed_dispatch(ctx, store.begin_cold_create_allocation(ctx).await)
}

pub(super) fn confirmed_dispatch(
    ctx: &OperationContext,
    outcome: Result<TransitionOutcome, SandboxStoreError>,
) -> Result<(), PhaseBError> {
    match outcome.map_err(|_| retry(ctx))? {
        TransitionOutcome::Applied => Ok(()),
        TransitionOutcome::StaleFence => Err(PhaseBError::CustodyLost),
        TransitionOutcome::Superseded => Err(retry(ctx)),
    }
}

pub(super) async fn save_progress(
    store: &MongoSandboxStore,
    ctx: &OperationContext,
    parent: &mut Sandbox,
    release: Option<&layer3_adapter::ReleasedRuntime>,
) -> Result<(), PhaseBError> {
    let revision = parent.revision;
    parent.revision = revision.checked_add(1).ok_or(PhaseBError::Fatal)?;
    parent.updated_at = parent.updated_at.clone().max(layer2_core::now_rfc3339());
    let outcome = match release {
        Some(release) => {
            store
                .save_cold_create_progress_against_release(ctx, revision, parent, release)
                .await
        }
        None => store.save_cold_create_progress(ctx, revision, parent).await,
    };
    match outcome.map_err(|_| retry(ctx))? {
        TransitionOutcome::Applied => Ok(()),
        TransitionOutcome::StaleFence => Err(PhaseBError::CustodyLost),
        TransitionOutcome::Superseded => Err(retry(ctx)),
    }
}

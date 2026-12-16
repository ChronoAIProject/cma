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
    let revision = dispatch::advance_revision(parent)?;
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

// Admitting an early Agent advances the parent's activity timestamps and revision.
// Reuse this provider result only when the rest of its preimage is unchanged.
pub(super) fn retain_home_observation(
    mut observed: Sandbox,
    previous: Option<Box<layer2_core::sandbox::SandboxHome>>,
    mut current: Sandbox,
) -> Option<Sandbox> {
    if current.revision < observed.revision || current.last_activity_at < observed.last_activity_at
    {
        return None;
    }
    let home = std::mem::replace(&mut observed.lifecycle.home, previous);
    observed.revision = current.revision;
    observed.updated_at.clone_from(&current.updated_at);
    observed
        .last_activity_at
        .clone_from(&current.last_activity_at);
    if observed != current {
        return None;
    }
    current.lifecycle.home = home;
    Some(current)
}

#[test]
fn a_home_observation_only_survives_an_activity_revision() {
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

    let mut before = MongoSandboxStore::retained_pause_fixture_sandbox();
    before.runtime = None;
    before.status = layer2_core::sandbox::SandboxStatus::Provisioning;
    let lease = ActiveOpLease::successor(
        None,
        format!("create:{}", before.id),
        MajorOpKind::ProvisionSandbox,
        "creator".into(),
        0,
    )
    .unwrap();
    before.hydrate_operation_lease(Some(lease.clone()));
    let mut observed = before.clone();
    observed.revision += 1;
    let allocated = observed.lifecycle.home.as_ref().unwrap().clone();
    before.lifecycle.home.as_mut().unwrap().receipt = None;
    let merge =
        |current| retain_home_observation(observed.clone(), before.lifecycle.home.clone(), current);
    assert!(merge(before.clone()).is_none());
    let mut admitted = before.clone();
    admitted.revision += 1;
    admitted.last_activity_at = "2099-01-01T00:00:00Z".into();
    admitted.updated_at.clone_from(&admitted.last_activity_at);
    let mut expected = admitted.clone();
    expected.lifecycle.home = Some(allocated);
    assert_eq!(merge(admitted.clone()), Some(expected));
    let mut changed = admitted.clone();
    changed.lifecycle.home = None;
    assert!(merge(changed).is_none());
    let mut changed = admitted.clone();
    changed.owner = layer2_core::SubjectId("new-owner".into());
    assert!(merge(changed).is_none());
    let mut changed = admitted.clone();
    changed.status = layer2_core::sandbox::SandboxStatus::Retiring;
    assert!(merge(changed).is_none());
    let mut successor = lease;
    successor.op_fence += 1;
    admitted.hydrate_operation_lease(Some(successor));
    assert!(merge(admitted).is_none());
}

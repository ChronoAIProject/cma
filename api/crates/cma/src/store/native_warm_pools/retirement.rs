//! Retirement needs current release authority plus every durable allocation.
use super::*;
use layer2_core::sandbox::{Sandbox, SandboxStatus, WarmSandbox, WarmSandboxState};
use layer3_adapter::{agent_sandbox::NativePoolDrain, HomeVolumeAttachment};

mod eligibility;
pub(super) mod machine_selection;
mod quarantine_scope;
mod standard_fence;
use eligibility::{owned_home, warm_blocks};
use standard_fence::standard_policy_superseded;
pub(super) use standard_fence::{agent_selection_ambiguous, begin};

const MAX_RECORDS: i64 = 10_000;

pub(super) fn release_scope(store: &MongoNativeWarmPools, machine: bool) -> Document {
    let mut scope = store.scope();
    scope.insert(
        "machine",
        if machine {
            mongodb::bson::Bson::Boolean(true)
        } else {
            doc! {"$ne": true}.into()
        },
    );
    scope
}

pub(super) fn release_order(machine: bool) -> Document {
    let mut order = doc! {"activated_at": -1};
    if machine {
        order.insert("machine_plan_activated_at", -1);
    } else {
        order.insert("agent_plan_activated_at", -1);
    }
    // Prefer a live target over a retiring/retired same-timestamp policy plan.
    order.insert("retired", 1);
    order.insert("retiring", 1);
    order
}

pub(super) async fn activate(store: &MongoNativeWarmPools, id: &str) -> Result<(), WarmPoolError> {
    let candidate = store
        .find(id)
        .await?
        .filter(|row| !row.retiring && !row.retired)
        .ok_or(WarmPoolError::Conflict)?;
    if candidate.machine {
        machine_selection::activate(store, &candidate).await?;
    } else {
        store.activate_agent(&candidate).await?;
    }
    let row = store
        .find(id)
        .await?
        .filter(|row| row.activated_at.is_some() && !row.retiring && !row.retired)
        .ok_or(WarmPoolError::Conflict)?;
    let mut scope = release_scope(store, row.machine);
    scope.insert("activated_at", doc! {"$type":"date"});
    let latest = store
        .targets
        .find_one(scope)
        .sort(release_order(row.machine))
        .await
        .map_err(|_| WarmPoolError::Unavailable)?
        .ok_or(WarmPoolError::Conflict)?;
    // API rollbacks keep the released runtime pointer. An older process must
    // not start serving new allocations with a previously superseded default.
    if latest.plan.spec.image.uri != row.plan.spec.image.uri
        || latest.retiring
        || latest.retired
        || (row.machine && (latest.id != row.id || row.machine_plan_activated_at.is_none()))
        || (!row.machine && (latest.id != row.id || row.agent_plan_activated_at.is_none()))
    {
        return Err(WarmPoolError::Conflict);
    }
    let mut ambiguous = release_scope(store, row.machine);
    ambiguous.extend(doc! {"activated_at":latest.activated_at,
    "plan.spec.image.uri":{"$ne":&row.plan.spec.image.uri}});
    if store
        .targets
        .find_one(ambiguous)
        .await
        .map_err(|_| WarmPoolError::Unavailable)?
        .is_some()
    {
        return Err(WarmPoolError::Conflict);
    }
    if row.machine && machine_selection_ambiguous(store, &row).await? {
        return Err(WarmPoolError::Conflict);
    }
    if !row.machine && agent_selection_ambiguous(store, &row).await? {
        return Err(WarmPoolError::Conflict);
    }
    Ok(())
}

pub(super) async fn machine_selection_ambiguous(
    store: &MongoNativeWarmPools,
    selected: &PoolTarget,
) -> Result<bool, WarmPoolError> {
    let Some(at) = selected.machine_plan_activated_at else {
        return Ok(true);
    };
    let mut scope = release_scope(store, true);
    scope.extend(doc! {"activated_at": selected.activated_at,
    "machine_plan_activated_at": at, "_id": {"$ne": &selected.id}});
    Ok(store
        .targets
        .find_one(scope)
        .await
        .map_err(|_| WarmPoolError::Unavailable)?
        .is_some())
}

async fn authorized(
    store: &MongoNativeWarmPools,
    target: &PoolTarget,
    image: &str,
) -> Result<bool, WarmPoolError> {
    let observed = store
        .targets
        .find_one(fence(target))
        .await
        .map_err(|_| WarmPoolError::Unavailable)?
        .ok_or(WarmPoolError::Conflict)?;
    if observed.machine_plan_activated_at != target.machine_plan_activated_at
        || observed.agent_plan_activated_at != target.agent_plan_activated_at
    {
        return Err(WarmPoolError::Conflict);
    }
    // Tombstones retain release order even after old capacity is removed.
    let mut scope = release_scope(store, target.machine);
    scope.insert("activated_at", doc! {"$type":"date"});
    let latest_row = store
        .targets
        .find_one(scope)
        .sort(release_order(target.machine))
        .await
        .map_err(|_| WarmPoolError::Unavailable)?;
    let Some(selected) = latest_row else {
        return Ok(false);
    };
    let Some(latest) = selected.activated_at else {
        return Ok(false);
    };
    if selected.plan.spec.image.uri != image || selected.retiring || selected.retired {
        return Ok(false);
    }
    let same_image = target.plan.spec.image.uri == image;
    let exact_machine_retirement = target.machine && same_image;
    let settle_from = if exact_machine_retirement {
        let Some(selected_at) = selected.machine_plan_activated_at else {
            return Ok(false);
        };
        if target.id == selected.id
            || target.activated_at.is_some_and(|at| at != latest)
            || target
                .machine_plan_activated_at
                .is_some_and(|at| at >= selected_at)
        {
            return Ok(false);
        }
        selected_at
    } else if !target.machine && same_image {
        // Require a uniquely selected, strictly newer Standard policy
        // generation on the same image before authorizing retirement.
        if !standard_policy_superseded(target, &selected) {
            return Ok(false);
        }
        let Some(selected_at) = selected.agent_plan_activated_at else {
            return Ok(false);
        };
        selected_at
    } else {
        if target.activated_at.is_some_and(|at| at >= latest) {
            return Ok(false);
        }
        latest
    };
    // Allow rollout and bounded pre-selection work to settle; ownership safety
    // still comes from the complete durable scan and provider graph proof.
    if DateTime::now()
        .timestamp_millis()
        .saturating_sub(settle_from.timestamp_millis())
        < crate::warm_pools::RELEASE_SETTLE.as_millis() as i64
    {
        return Ok(false);
    }
    // A same-millisecond tie between different releases is ambiguous. Retired
    // plans on the selected image do not invalidate its live replacement.
    let mut conflict = release_scope(store, target.machine);
    conflict.insert("activated_at", latest);
    conflict.insert("plan.spec.image.uri", doc! {"$ne": image});
    if target.machine
        && selected.machine_plan_activated_at.is_some()
        && machine_selection_ambiguous(store, &selected).await?
    {
        return Ok(false);
    }
    if !target.machine
        && selected.agent_plan_activated_at.is_some()
        && agent_selection_ambiguous(store, &selected).await?
    {
        return Ok(false);
    }
    Ok(store
        .targets
        .find_one(conflict)
        .await
        .map_err(|_| WarmPoolError::Unavailable)?
        .is_none())
}

async fn documents(
    store: &MongoNativeWarmPools,
    name: &str,
    filter: Document,
) -> Result<Vec<Document>, WarmPoolError> {
    documents_ordered(store, name, filter, Some(doc! {"_id": 1})).await
}

async fn documents_ordered(
    store: &MongoNativeWarmPools,
    name: &str,
    filter: Document,
    sort: Option<Document>,
) -> Result<Vec<Document>, WarmPoolError> {
    let collection = majority_collection::<Document>(&store.database, name);
    let mut find = collection.find(filter).limit(MAX_RECORDS + 1);
    if let Some(sort) = sort {
        find = find.sort(sort);
    }
    let rows: Vec<_> = find
        .await
        .map_err(|_| WarmPoolError::Unavailable)?
        .try_collect()
        .await
        .map_err(|_| WarmPoolError::Unavailable)?;
    if rows.len() > MAX_RECORDS as usize {
        return Err(WarmPoolError::Unavailable);
    }
    Ok(rows)
}

pub(super) async fn homes(
    store: &MongoNativeWarmPools,
    target: &PoolTarget,
    image: &str,
) -> Result<Option<Vec<HomeVolumeAttachment>>, WarmPoolError> {
    Ok(scan(store, target, image, false)
        .await?
        .into_drain()
        .map(|e| e.homes))
}

pub(super) async fn drain_homes(
    store: &MongoNativeWarmPools,
    target: &PoolTarget,
    image: &str,
) -> Result<RetirementScan, WarmPoolError> {
    scan(store, target, image, true).await
}

async fn scan(
    store: &MongoNativeWarmPools,
    target: &PoolTarget,
    image: &str,
    draining: bool,
) -> Result<RetirementScan, WarmPoolError> {
    if !authorized(store, target, image).await? {
        return Ok(deferred(target, "release_settling", "The current release is not confirmed or is still settling. Verify its active image and allow the release to settle."));
    }
    // Inspect the operation first. If it has finished, the later Sandbox
    // scan sees any home it created before publishing that outcome.
    if store.released_lanes.is_some()
        && crate::store::agent_lifecycle_operations::released::protects_pool(
            &store.database,
            target.machine,
            &target.plan.spec.image.uri,
            (target.machine && target.plan.spec.image.uri == image).then_some(
                layer3_adapter::SandboxCapacity {
                    cpu_millis: target.plan.spec.cpu_millis,
                    memory_mib: target.plan.spec.memory_mib,
                },
            ),
        )
        .await
        .map_err(|_| WarmPoolError::Unavailable)?
    {
        return Ok(deferred(target, "lifecycle_admission", "A lifecycle operation still depends on this pool. Let the operation finish before retirement."));
    }
    let mut evidence = NativePoolDrain::default();
    let mut quarantined = false;
    for document in documents(store, "sandboxes", retirement_sandbox_filter()).await? {
        if crate::store::sandbox_quarantine::contains(&document) {
            if quarantine_scope::quarantined_blocks_target(&document, target) {
                // Target dependency cannot be ruled out. Preserve the hold while
                // checking for independent blockers that must still fail startup.
                quarantined = true;
            }
            continue;
        }
        let sandbox = crate::store::sandboxes::read_sandbox(&document)
            .map_err(|_| WarmPoolError::Unavailable)?;
        match owned_home(&sandbox, target, image)? {
            eligibility::Owned::Blocked => {
                if !draining {
                    return Ok(deferred(target, "sandbox_in_use", "A Sandbox still depends on this pool. Keep the original definitions until the dependency clears."));
                }
                if let Some(home) = eligibility::settled_native_home(&sandbox, target)? {
                    evidence.homes.push(home);
                    continue;
                }
                let Some(native) = sandbox
                    .lifecycle
                    .home
                    .as_ref()
                    .and_then(|home| home.native_pool.as_ref())
                else {
                    return Ok(deferred(target, "sandbox_unsettled", "A Sandbox allocation is still unresolved. Check the saved allocation and wait for its Claim to settle."));
                };
                if target.binding.as_ref() != Some(&native.request.pool) {
                    return Ok(deferred(target, "sandbox_unsettled", "A Sandbox allocation is still unresolved. Check the saved allocation and wait for its Claim to settle."));
                }
                let Some(claim) = native.claim.as_ref().filter(|claim| {
                    !native.cleaned
                        && native.cleanup.is_none()
                        && claim.request == native.request
                        && claim.sandbox_name.is_some()
                }) else {
                    return Ok(deferred(target, "sandbox_unsettled", "A Sandbox allocation is still unresolved. Check the saved allocation and wait for its Claim to settle."));
                };
                evidence.claims.push(claim.clone());
            }
            eligibility::Owned::Retained(home) => evidence.homes.push(*home),
            eligibility::Owned::Unrelated => (),
        }
    }
    for document in documents_ordered(
        store,
        "native_prepared_sandboxes",
        retirement_prepared_filter(),
        None,
    )
    .await?
    {
        if let Some(warm) = crate::store::native_prepared::unowned_for_retirement(&document)
            .map_err(|_| WarmPoolError::Unavailable)?
        {
            if warm_blocks(&warm, target, image)? {
                return Ok(deferred(target, "prepared_reservation", "A prepared Sandbox reservation still depends on this pool. Allow the reservation to settle."));
            }
        }
    }
    for document in
        documents_ordered(store, "warm_sandboxes", retirement_warm_filter(), None).await?
    {
        let warm = crate::store::warm_sandboxes::read(&document)
            .map_err(|_| WarmPoolError::Unavailable)?;
        if warm_blocks(&warm, target, image)? {
            return Ok(deferred(target, "legacy_warm_sandbox", "A retained warm Sandbox still depends on this pool. Check the legacy allocation and let it settle."));
        }
    }
    // This runs again after the provider's admission marker. Every allocation
    // persists its reservation before selection/Claim I/O; the fresh scan thus
    // catches work that crossed the earlier selection before the marker.
    if !authorized(store, target, image).await? {
        return Ok(deferred(target, "release_settling", "The current release is not confirmed or is still settling. Verify its active image and allow the release to settle."));
    }
    if quarantined {
        log_deferral(target, "quarantined_sandbox");
        return Ok(RetirementScan::QuarantinedSandbox);
    }
    Ok(RetirementScan::Ready(evidence))
}

/// Retirement used to defer silently, leaving obsolete capacity running with
/// no sign of why. Name the blocking class so a stuck record is diagnosable.
fn deferred(target: &PoolTarget, reason: &'static str, message: &'static str) -> RetirementScan {
    log_deferral(target, reason);
    RetirementScan::Blocked(PoolFailure::retirement(reason, message))
}

fn log_deferral(target: &PoolTarget, reason: &'static str) {
    tracing::info!(
        target: "cma::warm_pools",
        pool = %target.id,
        machine = target.machine,
        reason,
        "native warm pool retirement deferred"
    );
}

pub(super) async fn remove(
    store: &MongoNativeWarmPools,
    target: &PoolTarget,
) -> Result<(), WarmPoolError> {
    let mut filter = fence(target);
    filter.extend(doc! {"retiring":true,"target_replicas":0_i64});
    // Keep the immutable activation/identity tombstone. Physically removing it
    // would let an old API recreate its deterministic target with a fresh date.
    store
        .check_fenced_write(store.targets.update_one(filter, tombstone(target)).await)
        .await
}

pub(super) fn tombstone(target: &PoolTarget) -> Document {
    doc! {"$set": {
        "retired": true, "lease": mongodb::bson::Bson::Null,
        "lease_until": DateTime::from_millis(0), "error": mongodb::bson::Bson::Null,
        "reconciliation_failure": mongodb::bson::Bson::Null,
        "applied_revision": target.revision,
    }}
}

/// Exclude settled historical Retired records so scans stay bounded as
/// retired Sandboxes accumulate. Quarantined, non-retired, or unreleased-home
/// rows remain included for strict ownership and corruption checks.
pub(super) fn retirement_sandbox_filter() -> Document {
    doc! {
        "$nor": [
            {
                "status": "retired",
                "record.status": "retired",
                crate::store::sandbox_quarantine::FIELD: {"$exists": false},
                "record.lifecycle.home.released": true,
            },
            {
                "status": "retired",
                "record.status": "retired",
                crate::store::sandbox_quarantine::FIELD: {"$exists": false},
                "record.lifecycle.home": mongodb::bson::Bson::Null,
                "record.runtime": mongodb::bson::Bson::Null,
                "record.lifecycle.suspended_runtime": mongodb::bson::Bson::Null,
                "record.lifecycle.runtime_update": mongodb::bson::Bson::Null,
            },
        ]
    }
}

/// Exclude settled terminal prepared reservations ONLY when top-level `state`
/// and payload `record.payload.state` agree on `claimed` or `retired`.
/// Each `$or` branch aligns with `(kind, state, record.payload.state)` so valid
/// terminal rows are never fetched while active, missing, unknown, or
/// disagreeing rows (e.g. top-level `retired` with payload `retiring`) remain
/// read and hold retirement fail-closed.
pub(super) fn retirement_prepared_filter() -> Document {
    doc! {
        "$or": [
            { "kind": "reservation", "state": { "$nin": ["claimed", "retired"] } },
            { "kind": "reservation", "state": "claimed", "record.payload.state": { "$ne": "claimed" } },
            { "kind": "reservation", "state": "retired", "record.payload.state": { "$ne": "retired" } },
        ],
    }
}

/// Exclude settled terminal legacy warm sandboxes ONLY when top-level `state`
/// and payload `record.state` agree on `claimed` or `retired`.
/// Each `$or` branch aligns with `(state, record.state)` so valid terminal rows
/// are never fetched while active, missing, unknown, or disagreeing rows remain
/// read and hold retirement fail-closed.
pub(super) fn retirement_warm_filter() -> Document {
    doc! {
        "$or": [
            { "state": { "$nin": ["claimed", "retired"] } },
            { "state": "claimed", "record.state": { "$ne": "claimed" } },
            { "state": "retired", "record.state": { "$ne": "retired" } },
        ],
    }
}

#[cfg(test)]
pub(super) mod eligibility_tests;
#[cfg(test)]
mod quarantine_scope_tests;
#[cfg(test)]
mod resilience_tests;
#[cfg(test)]
mod tests;

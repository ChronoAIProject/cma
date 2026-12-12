//! Project Warm Pool v2 targets onto the operator `WarmPoolView` wire shape.
//!
//! The released admin client decodes `status` as `pending | ready | disabled |
//! unavailable` and `retirement_status` as `pending | drained`, so the five
//! lifecycle states map onto that vocabulary instead of extending it.
use layer1_public::rest::admin::warm_pools::WarmPoolView;
use layer2_core::warm_pool::{LaneRelease, WarmPoolStatus};

use super::ports::{PoolObservation, PoolTargetRecord};

const DEGRADED: &str = "Native provider reports zero Ready members; the pool is degraded.";

pub(crate) fn project(
    record: &PoolTargetRecord,
    observation: Option<PoolObservation>,
    lanes: &[LaneRelease],
) -> WarmPoolView {
    let target = &record.target;
    let spec = &record.configuration.spec;
    let applied =
        target.op_lease.is_none() && !record.reconcile_requested && record.binding.is_some();
    let observed = observation.is_some_and(|observed| {
        observed.observed && observed.desired_replicas == target.target_replicas
    });
    let ready = observation
        .filter(|_| observed)
        .map(|observed| observed.ready_replicas);
    let failure = record.last_reconciliation_failure.clone();
    let status = match target.status {
        WarmPoolStatus::Retired => "disabled",
        _ if failure.is_some() => "unavailable",
        // Disabling a pool shows `disabled` immediately. The provider converges
        // afterwards, and scales to zero only once in-flight claims settle.
        WarmPoolStatus::Preparing | WarmPoolStatus::Active if target.target_replicas == 0 => {
            "disabled"
        }
        WarmPoolStatus::Preparing => "pending",
        _ if !applied || !observed => "pending",
        _ => match (target.target_replicas, ready) {
            (0, Some(0)) => "disabled",
            (wanted, Some(count)) if wanted > 0 && count >= wanted => "ready",
            _ => "pending",
        },
    };
    let retirement_status = match target.status {
        WarmPoolStatus::Draining if applied && target.target_replicas == 0 && ready == Some(0) => {
            Some("drained")
        }
        WarmPoolStatus::Draining | WarmPoolStatus::Removing => Some("pending"),
        WarmPoolStatus::Retired => Some("drained"),
        WarmPoolStatus::Preparing | WarmPoolStatus::Active => None,
    };
    let degraded = target.status == WarmPoolStatus::Active
        && applied
        && target.target_replicas > 0
        && ready == Some(0);
    WarmPoolView {
        prepared_slots: record.prepared_slots,
        id: target.pool_id.clone(),
        revision: record.revision,
        image: spec.image.uri.clone(),
        config_sha256: record.configuration.config_sha256.clone(),
        cpu_millis: spec.cpu_millis,
        memory_mib: spec.memory_mib,
        target_replicas: target.target_replicas,
        provider_target_replicas: observation.map(|observed| observed.desired_replicas),
        ready_replicas: ready,
        observed,
        status: status.into(),
        retirement_status: retirement_status.map(str::to_owned),
        resource_name: record.binding.as_ref().map(|binding| binding.name.clone()),
        error: failure.or_else(|| degraded.then(|| DEGRADED.to_owned())),
        reconciliation_failure: None,
        machine: target.lane_machine,
        current_runtime: Some(serves_lane(lanes, &target.pool_id)),
    }
}

/// True when a lane's active default is this pool.
pub(crate) fn serves_lane(lanes: &[LaneRelease], pool_id: &str) -> bool {
    lanes
        .iter()
        .any(|lane| lane.active_default_pool_id.as_deref() == Some(pool_id))
}

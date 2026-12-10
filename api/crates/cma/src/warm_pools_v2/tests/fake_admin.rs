//! The fake store's three-state operator admission ledger.
use layer1_public::rest::admin::warm_pools::AdminWriteStatus;
use layer2_core::warm_pool::{pool_shard_id, WarmPoolStatus, WarmPoolTarget};

use super::super::ports::{AdminAdmission, AdminPoolWrite, WarmPoolV2Error};
use super::fake_store::{record_for, Admission, StoreState};

pub(super) fn admit(
    state: &mut StoreState,
    write: &AdminPoolWrite,
) -> Result<AdminAdmission, WarmPoolV2Error> {
    let ledger_key = write
        .idempotency_key
        .clone()
        .map(|key| (write.caller_subject.clone(), write.route, key));
    if let Some(key) = &ledger_key {
        if let Some(admission) = state.admissions.get(key).cloned() {
            if admission.digest != write.payload_digest {
                return Ok(AdminAdmission::PayloadMismatch);
            }
            let record = state.targets[&admission.pool_id].clone();
            return Ok(AdminAdmission::Written {
                record,
                status: if admission.settled {
                    AdminWriteStatus::Ok200
                } else {
                    AdminWriteStatus::Accepted202
                },
                disabled_pool: None,
                replay: true,
            });
        }
    }
    let existing = state.targets.get(&write.pool_id).cloned();
    match (&existing, write.expected_revision) {
        (None, Some(_)) => return Ok(AdminAdmission::NotFound),
        (Some(record), Some(revision)) if record.revision != revision => {
            return Ok(AdminAdmission::RevisionConflict)
        }
        _ => {}
    }
    if let Some(record) = &existing {
        let status = record.target.status;
        if !matches!(status, WarmPoolStatus::Preparing | WarmPoolStatus::Active) {
            return Ok(AdminAdmission::NotWritable(status));
        }
    }
    let op_id = state.next_admin_op_id();
    let record = match existing {
        Some(mut record) => {
            let incumbent = record.target.op_lease.as_ref().map_or(0, |l| l.op_fence);
            let last_seen = state
                .last_leases
                .get(&write.pool_id)
                .map_or(0, |l| l.op_fence);
            record.last_op_fence = record.last_op_fence.max(incumbent).max(last_seen) + 1;
            if let Some(replicas) = write.target_replicas {
                record.target.target_replicas = replicas;
            }
            record.target.op_lease = None;
            record.reconcile_requested = true;
            // As the store's resize CAS: the predecessor's failure is superseded.
            record.last_reconciliation_failure = None;
            record.revision += 1;
            record
        }
        None => {
            let replicas = write.target_replicas.unwrap_or(0);
            let mut record = record_for(
                WarmPoolTarget {
                    pool_id: write.pool_id.clone(),
                    shard_id: pool_shard_id(&write.pool_id),
                    lane_machine: write.lane.is_machine(),
                    mode: layer2_core::warm_pool::WarmPoolMode::LaneDefault,
                    status: WarmPoolStatus::Preparing,
                    isolation_profile_sha256: write.isolation_profile_sha256.clone(),
                    target_replicas: replicas,
                    operator_replicas: Some(replicas),
                    active_claims: 0,
                    release_seq: 0,
                    retire_eligible_after_ms: None,
                    last_detached_at_ms: write.now_ms,
                    idle_ttl_ms: None,
                    op_lease: None,
                },
                write
                    .configuration
                    .clone()
                    .expect("create write carries configuration"),
            );
            record.reconcile_requested = true;
            record
        }
    };
    if write.configuration.is_some() {
        if let Some(lane) = state.lanes.get_mut(&write.lane) {
            lane.active_default_pool_id = Some(write.pool_id.clone());
            lane.active_image = Some(record.configuration.spec.image.uri.clone());
            lane.active_operator_replicas = write.target_replicas;
            lane.release_seq += 1;
        }
    }
    state.targets.insert(write.pool_id.clone(), record.clone());
    if let Some(key) = ledger_key {
        state
            .pending_admin_ops
            .insert(write.pool_id.clone(), op_id.clone());
        state.admissions.insert(
            key,
            Admission {
                digest: write.payload_digest.clone(),
                op_id,
                pool_id: write.pool_id.clone(),
                settled: false,
            },
        );
    } else {
        state.pending_admin_ops.remove(&write.pool_id);
    }
    state.count_write();
    Ok(AdminAdmission::Written {
        record,
        status: AdminWriteStatus::Accepted202,
        disabled_pool: None,
        replay: false,
    })
}

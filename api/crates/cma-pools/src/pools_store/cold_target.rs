//! Ensure an on-demand target in the caller's snapshot transaction.

use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};
use serde::{de::DeserializeOwned, Serialize};

use super::target_bson::{decode_pool_target, encode_pool_target, WarmPoolTargetDoc};
use crate::{
    target_operation::{
        cold_target_initial_idle_ttl, cold_target_request_complete, cold_target_reusable,
        ColdTargetRequest,
    },
    warm_pool::{
        pool_shard_id, PoolOpKind, PoolOpLease, WarmPoolLane, WarmPoolMode, WarmPoolStatus,
        WarmPoolTarget,
    },
};

/// Inputs for ensuring an on-demand zero-replica cold pool target (`PoolOp 3`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnsureColdTargetInput<Configuration> {
    pub pool_id: String,
    pub lane: WarmPoolLane,
    pub image: String,
    pub isolation_profile_sha256: String,
    pub configuration: Option<Configuration>,
    pub idle_ttl_ms: Option<i64>,
    pub op_id: String,
    pub owner_member: String,
    pub now_ms: i64,
}

/// A request admitted before its caller opens a transaction.
pub struct ValidatedColdTargetInput<'a, Configuration>(&'a EnsureColdTargetInput<Configuration>);

/// Failure to admit or store the on-demand target.
#[derive(Debug, thiserror::Error)]
pub enum PoolColdTargetError {
    #[error(transparent)]
    Mongo(#[from] mongodb::error::Error),
    #[error("invalid cold pool field {0}")]
    Invalid(&'static str),
    #[error("cold pool is not writable in status `{status}`")]
    NotWritable { status: WarmPoolStatus },
}

impl<Configuration> EnsureColdTargetInput<Configuration> {
    /// Admit the actual request with no database I/O.
    // formal: core — Borrow the same inputs and retain the whole request only after admission. | target_operation::cold_target_request_complete
    pub fn validate(&self) -> Result<ValidatedColdTargetInput<'_, Configuration>, PoolColdTargetError> {
        if !cold_target_request_complete(&ColdTargetRequest {
            pool: &self.pool_id,
            image: &self.image,
            operation: &self.op_id,
            owner: &self.owner_member,
            idle_ttl_ms: self.idle_ttl_ms,
        }) {
            return Err(PoolColdTargetError::Invalid("ensure_cold_target_input"));
        }
        Ok(ValidatedColdTargetInput(self))
    }
}

/// Read or insert the admitted target using the caller's original session.
// formal: blocked — Reuse the stored writable target or insert its first record and lease. | mongodb::ClientSession and BSON | cold_target_reusable decides which statuses can be read back, PoolOpLease::successor admits the initial lease, and cold_target_initial_idle_ttl preserves the configured TTL. | cold_target_ensure_keeps_its_original_row_and_lease
pub async fn ensure_native_cold_target<Configuration, Binding>(
    targets: &Collection<Document>,
    session: &mut ClientSession,
    request: &ValidatedColdTargetInput<'_, Configuration>,
) -> Result<WarmPoolTargetDoc<Configuration, Binding>, PoolColdTargetError>
where
    Configuration: Clone + DeserializeOwned + Serialize,
    Binding: DeserializeOwned + Serialize,
{
    let input = request.0;
    if let Some(raw) = targets
        .find_one(doc! { "_id": &input.pool_id })
        .session(&mut *session)
        .await?
    {
        let existing =
            decode_pool_target(&raw).map_err(|error| PoolColdTargetError::Invalid(error.0))?;
        let status = existing.target.status;
        return if cold_target_reusable(status) {
            Ok(existing)
        } else {
            Err(PoolColdTargetError::NotWritable { status })
        };
    }

    let lease = PoolOpLease::successor(
        None,
        input.op_id.clone(),
        PoolOpKind::EnsureColdPool,
        input.owner_member.clone(),
        input.now_ms,
    )
    .ok_or(PoolColdTargetError::Invalid("cold_pool_op_lease"))?;
    let lease_fence = lease.op_fence;
    let row = WarmPoolTargetDoc {
        target: WarmPoolTarget {
            pool_id: input.pool_id.clone(),
            shard_id: pool_shard_id(&input.pool_id),
            lane_machine: input.lane.is_machine(),
            mode: WarmPoolMode::OnDemandCold,
            status: WarmPoolStatus::Preparing,
            isolation_profile_sha256: input.isolation_profile_sha256.clone(),
            target_replicas: 0,
            operator_replicas: None,
            active_claims: 0,
            release_seq: 0,
            retire_eligible_after_ms: None,
            last_detached_at_ms: input.now_ms,
            idle_ttl_ms: Some(cold_target_initial_idle_ttl(input.idle_ttl_ms)),
            op_lease: Some(lease),
        },
        image: input.image.clone(),
        configuration: input.configuration.clone(),
        binding: None,
        revision: 1,
        last_op_fence: lease_fence,
        reconcile_requested: false,
        pending_admin_settlement: None,
        observed_ready_replicas: 0,
        observed_spec_replicas: 0,
        last_reconciled_at_ms: None,
        last_error: None,
        created_at_ms: input.now_ms,
        updated_at_ms: input.now_ms,
    };
    let encoded = encode_pool_target(&row)
        .map_err(|error| PoolColdTargetError::Invalid(error.0))?;
    targets.insert_one(encoded).session(session).await?;
    Ok(row)
}

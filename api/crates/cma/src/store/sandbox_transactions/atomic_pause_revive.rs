//! Admission for numbered lifecycle operations on a retained Sandbox home.

use crate::store::sandbox_mongo::{signed, MongoSandboxStore};
use crate::store::sandbox_transactions::ApplyError;
use crate::store::sandboxes::{read_sandbox, sandbox_replacement_fields};
use cma_am_mongo_primitives::guarded::{preempt_with_fence, GuardedWriteError, PreemptionOutcome};
use layer2_core::sandbox::lifecycle::{
    admit, ActiveOpLease, AdmissionDecision, AdmissionRequest, AdmissionState, MajorOpKind,
    SandboxStatus,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxReviveCause, SandboxWorkStep};
use mongodb::bson::{self, doc, Bson, DateTime};
use mongodb::ClientSession;

/// A caller that admits a Paused image update supplies its authorized target,
/// as well as the operation identity its request receipt will retain.
pub(in crate::store) struct SameImageRevive<'a> {
    pub operation_id: &'a str,
    pub owner_member: &'a str,
    pub owner_epoch: u64,
    pub cause: SandboxReviveCause,
    pub at: &'a str,
    pub pending_followup_update: Option<&'a str>,
}

impl MongoSandboxStore {
    /// Admit Op 7 alongside the caller's receipt, after its authorization and
    /// release checks. The caller owns the transaction and any post-commit wake.
    pub(in crate::store) async fn admit_same_image_revive(
        &self,
        session: &mut ClientSession,
        expected: &Sandbox,
        request: SameImageRevive<'_>,
    ) -> Result<(Sandbox, ActiveOpLease), ApplyError> {
        let row = self
            .sandboxes
            .find_one(doc! { "_id": expected.id.as_str(), "owner": expected.owner.as_str() })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
        let current = read_sandbox(&row).map_err(ApplyError::Domain)?;
        let status = row
            .get("status")
            .cloned()
            .ok_or_else(|| corrupt("Sandbox status is absent".into()))?;
        let status = bson::deserialize_from_bson::<SandboxStatus>(status).ok();
        if current != *expected
            || status.is_none_or(|status| {
                admit(AdmissionState::new(status), AdmissionRequest::Revive)
                    != AdmissionDecision::Admit
            })
            || row
                .get("pending_followup_update")
                .is_some_and(|value| value != &Bson::Null)
        {
            return Err(conflict());
        }
        let image = current
            .retained_runtime_binding()
            .map(|binding| binding.runtime_version.as_str())
            .ok_or_else(conflict)?;
        let native = current
            .lifecycle
            .home
            .as_ref()
            .filter(|home| !home.released && home.receipt.is_some())
            .and_then(|home| home.native_pool.as_ref())
            .filter(|native| !native.cleaned && native.cleanup.is_none())
            .ok_or_else(conflict)?;
        let claim = native.claim.as_ref().ok_or_else(conflict)?;
        if image.is_empty()
            || claim.uid.is_empty()
            || claim.resource_version.is_empty()
            || request.owner_epoch == 0
            || request.pending_followup_update.is_some_and(|target| {
                target.is_empty()
                    || target == image
                    || request.cause != SandboxReviveCause::ExplicitRequest
            })
        {
            return Err(conflict());
        }
        let previous = match row.get("op_lease") {
            None | Some(Bson::Null) => None,
            Some(value) => Some(
                bson::deserialize_from_bson::<ActiveOpLease>(value.clone())
                    .map_err(|error| corrupt(error.to_string()))?,
            ),
        };
        let lease = ActiveOpLease::successor(
            previous.as_ref(),
            request.operation_id.into(),
            MajorOpKind::ReviveSandbox,
            request.owner_member.into(),
            DateTime::now().timestamp_millis(),
        )
        .ok_or_else(conflict)?;
        let saved_generation = match row.get("runtime_generation") {
            None | Some(Bson::Null) => 0,
            Some(Bson::Int32(value)) => u64::try_from(*value)
                .map_err(|_| corrupt("negative Sandbox runtime generation".into()))?,
            Some(Bson::Int64(value)) => u64::try_from(*value)
                .map_err(|_| corrupt("negative Sandbox runtime generation".into()))?,
            Some(_) => return Err(corrupt("invalid Sandbox runtime generation".into())),
        };
        let generation = saved_generation
            .max(current.lifecycle.runtime_generation_high_water)
            .checked_add(1)
            .ok_or_else(conflict)?;
        let mut next = current.clone();
        next.begin_revive(request.cause, request.at.into())
            .map_err(|_| conflict())?;
        // The embedded aggregate still validates against the historical shape.
        // The Op 7 lease is the sole dispatcher authority for this admission.
        next.work.step = SandboxWorkStep::None;
        next.lifecycle.runtime_generation_high_water = generation;
        let mut fields = sandbox_replacement_fields(&next).map_err(ApplyError::Domain)?;
        let shard_id = i32::from(layer2_core::sandbox_shard_id(current.id.as_str()));
        match row.get("shard_id") {
            None | Some(Bson::Null) => {}
            Some(Bson::Int32(value)) if *value == shard_id => {}
            Some(Bson::Int64(value)) if *value == i64::from(shard_id) => {}
            Some(_) => return Err(corrupt("Sandbox shard disagrees with its identity".into())),
        }
        fields.insert("shard_id", shard_id);
        let epoch = signed(request.owner_epoch, "owner epoch").map_err(corrupt)?;
        if row
            .get("owner_epoch")
            .is_some_and(|value| !numeric_matches(value, epoch))
        {
            return Err(conflict());
        }
        fields.insert("owner_epoch", epoch);
        fields.insert("op_attempt", 0_i64);
        // The retained claim remains the allocation that rollback must suspend.
        fields.insert(
            "op_quiescence_target",
            doc! {
                "kind": "allocation",
                "allocation_id": current.id.as_str(),
                "claim": { "uid": &claim.uid, "resource_version": &claim.resource_version },
                "controller": Bson::Null,
            },
        );
        fields.insert(
            "runtime_generation",
            signed(generation, "runtime generation").map_err(corrupt)?,
        );
        fields.insert("runtime_image", image);
        if let Some(target) = request.pending_followup_update {
            fields.insert("pending_followup_update", target);
        }
        let lease_document =
            bson::serialize_to_document(&lease).map_err(|error| corrupt(error.to_string()))?;
        match preempt_with_fence(
            &self.sandboxes,
            session,
            current.id.as_str(),
            lease_document,
            doc! {
                "$set": fields,
                "$unset": { "op_retry_at_ms": "", "op_rollback_cause": "" },
            },
        )
        .await
        .map_err(|error| match error {
            GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
            GuardedWriteError::Invalid(message) => corrupt(message),
        })? {
            PreemptionOutcome::Applied { fence } if fence == lease.op_fence => {
                tracing::debug!(
                    sandbox_id = %current.id,
                    operation_id = %lease.op_id,
                    fence,
                    generation,
                    "staged same-image Sandbox revive"
                );
                Ok((next, lease))
            }
            PreemptionOutcome::Applied { .. } => {
                Err(corrupt("Op 7 fence disagrees with admission".into()))
            }
            PreemptionOutcome::StaleFence | PreemptionOutcome::Superseded => Err(conflict()),
        }
    }
}

fn numeric_matches(value: &Bson, expected: i64) -> bool {
    match value {
        Bson::Int32(value) => i64::from(*value) == expected,
        Bson::Int64(value) => *value == expected,
        _ => false,
    }
}

fn conflict() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}

fn corrupt(message: String) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(message))
}

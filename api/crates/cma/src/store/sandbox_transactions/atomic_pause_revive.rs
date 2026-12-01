//! Admission for numbered lifecycle operations on a retained Sandbox home.

use crate::store::sandbox_mongo::{signed, MongoSandboxStore};
use crate::store::sandbox_transactions::ApplyError;
use crate::store::sandboxes::{read_sandbox, sandbox_replacement_fields};
use cma_am_mongo_primitives::guarded::{
    check_fence, preempt_with_fence, FenceCheck, GuardedWriteError, PreemptionOutcome,
    TransitionOutcome,
};
use cma_am_mongo_primitives::guarded_update;
use layer2_core::sandbox::lifecycle::{
    admit, ActiveOpLease, AdmissionDecision, AdmissionRequest, AdmissionState, MajorOpKind,
    OpExecPhase, SandboxStatus,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxEventKind, SandboxReviveCause, SandboxWorkStep};
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::ClientSession;
use serde::{Deserialize, Serialize};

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

pub(in crate::store) struct RetainedPause<'a> {
    pub operation_id: &'a str,
    pub owner_member: &'a str,
    pub owner_epoch: u64,
    pub at: &'a str,
    pub cause: RetainedPauseCause<'a>,
    pub notice: Option<String>,
}

pub(in crate::store) enum RetainedPauseCause<'a> {
    Manual,
    Inactivity { eligible_at: &'a str },
    SpendStop,
}

/// The boot and payload that are authorized to receive one retained reopen.
/// A renewed lease can repeat this dispatch. A replacement boot cannot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::store) struct ReviveBatchDispatch {
    pub runtime_id: String,
    pub boot_id: String,
    pub home_identity: String,
    pub payload_sha256: String,
}

impl MongoSandboxStore {
    /// Stage the parent of Op 6 in the session used to settle its children.
    /// Inactivity and SpendStop callers must fence their policy and quiet-work
    /// evidence in that same session before committing.
    pub(in crate::store) async fn stage_retained_pause(
        &self,
        session: &mut ClientSession,
        expected: &Sandbox,
        request: RetainedPause<'_>,
    ) -> Result<(Sandbox, ActiveOpLease), ApplyError> {
        let row = self
            .read_retained_admission(session, expected, AdmissionRequest::Pause)
            .await?;
        let (cause, eligible_at) = match request.cause {
            RetainedPauseCause::Manual => ("manual", Bson::Null),
            RetainedPauseCause::Inactivity { eligible_at } => {
                let at = layer2_core::seconds_from_rfc3339(request.at).ok_or_else(conflict)?;
                if layer2_core::seconds_from_rfc3339(eligible_at).is_none_or(|time| time > at)
                    || expected.profile.always_on == Some(true)
                {
                    return Err(conflict());
                }
                ("inactivity", Bson::from(eligible_at))
            }
            RetainedPauseCause::SpendStop => ("spend_stop", Bson::Null),
        };
        let runtime = expected.runtime.as_ref().ok_or_else(conflict)?;
        let generation = runtime
            .provision_generation
            .filter(|generation| *generation > 0)
            .ok_or_else(conflict)?;
        let generation = signed(generation, "runtime generation").map_err(corrupt)?;
        if runtime.runtime_version.is_empty()
            || row
                .get("runtime_generation")
                .is_some_and(|value| value != &Bson::Null && !numeric_matches(value, generation))
        {
            return Err(conflict());
        }
        let mut next = expected.clone();
        next.begin_pause(request.at.into(), request.notice)
            .map_err(|_| conflict())?;
        next.work.step = SandboxWorkStep::None;
        if self
            .legacy_reuse_blocks_quiescence(expected, &next, session)
            .await
            .map_err(ApplyError::Driver)?
        {
            return Err(conflict());
        }
        let mut fields = retained_operation_fields(&row, &next, request.owner_epoch)?;
        fields.insert("runtime_generation", generation);
        fields.insert("runtime_image", &runtime.runtime_version);
        fields.insert("op_pause_cause", cause);
        fields.insert("op_pause_eligible_at", eligible_at);
        let lease = self
            .retained_successor(
                &row,
                MajorOpKind::PauseSandbox,
                request.operation_id,
                request.owner_member,
            )
            .await?;
        self.stage_retained_operation(session, expected, &next, &lease, fields)
            .await?;
        Ok((next, lease))
    }

    /// Record the exact runtime and batch before network dispatch. A caller may
    /// send the batch only after this transaction's write is confirmed and must
    /// abort the transaction on error.
    pub(in crate::store) async fn stage_revive_batch(
        &self,
        session: &mut ClientSession,
        sandbox: &Sandbox,
        lease: &ActiveOpLease,
        owner_epoch: u64,
        dispatch: &ReviveBatchDispatch,
    ) -> Result<TransitionOutcome, ApplyError> {
        let id = sandbox.id.as_str();
        match check_fence(&self.sandboxes, session, id, lease.op_fence)
            .await
            .map_err(guarded_error)?
        {
            FenceCheck::Current => {}
            FenceCheck::StaleFence => return Ok(TransitionOutcome::StaleFence),
            FenceCheck::Superseded => return Ok(TransitionOutcome::Superseded),
        }
        let generation = sandbox.lifecycle.runtime_generation_high_water;
        let Some(source) = sandbox.lifecycle.suspended_runtime.as_ref() else {
            return Ok(TransitionOutcome::Superseded);
        };
        let valid_digest = |value: &str, length| {
            value.len() == length
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        };
        if lease.op_kind != MajorOpKind::ReviveSandbox
            || lease.phase != OpExecPhase::Executing
            || sandbox.status.name() != SandboxStatus::Reviving.as_str()
            || owner_epoch == 0
            || generation == 0
            || !valid_digest(&dispatch.boot_id, 32)
            || !valid_digest(&dispatch.payload_sha256, 64)
            || source.runtime_id != dispatch.runtime_id
            || source.boot_id.as_ref() == Some(&dispatch.boot_id)
            || sandbox
                .retained_home_recovery()
                .is_none_or(|home| home.home_identity != dispatch.home_identity)
        {
            return Ok(TransitionOutcome::Superseded);
        }
        let epoch = signed(owner_epoch, "owner epoch").map_err(corrupt)?;
        let generation = signed(generation, "runtime generation").map_err(corrupt)?;
        let predicate = doc! {
                "_id": id,
                "owner": sandbox.owner.as_str(),
                "revision": signed(sandbox.revision, "Sandbox revision").map_err(corrupt)?,
                "status": SandboxStatus::Reviving.as_str(),
                "owner_epoch": epoch,
                "runtime_generation": generation,
                "runtime_image": &source.runtime_version,
                "op_lease.op_id": &lease.op_id,
                "op_lease.op_kind": "revive_sandbox",
                "op_lease.op_fence": signed(lease.op_fence, "operation fence").map_err(corrupt)?,
                "op_lease.owner_member": &lease.owner_member,
                "op_lease.phase": "executing",
                "op_lease.deadline_at_ms": lease.deadline_at_ms,
                "$expr": { "$and": [
                    { "$in": [{ "$type": "$op_lease.lease_until_ms" }, ["int", "long"]] },
                    { "$in": [{ "$type": "$op_lease.deadline_at_ms" }, ["int", "long"]] },
                    { "$gt": ["$op_lease.lease_until_ms", { "$toLong": "$$NOW" }] },
                    { "$gt": ["$op_lease.deadline_at_ms", { "$toLong": "$$NOW" }] },
                ] },
        };
        let Some(row) = self
            .sandboxes
            .find_one(predicate.clone())
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
        else {
            return Ok(TransitionOutcome::Superseded);
        };
        if read_sandbox(&row).map_err(ApplyError::Domain)? != *sandbox
            || row
                .get("owner_epoch")
                .is_none_or(|value| !numeric_matches(value, epoch))
            || row
                .get("runtime_generation")
                .is_none_or(|value| !numeric_matches(value, generation))
        {
            return Ok(TransitionOutcome::Superseded);
        }
        let serialized =
            bson::serialize_to_bson(dispatch).map_err(|error| corrupt(error.to_string()))?;
        if let Some(existing) = row.get("op_revive_dispatch") {
            return if existing == &serialized {
                Ok(TransitionOutcome::Applied)
            } else {
                Err(conflict())
            };
        }
        let outcome = guarded_update!(
            &self.sandboxes,
            session,
            id,
            lease.op_fence,
            SandboxStatus::Reviving.as_str(),
            doc! { "$set": { "op_revive_dispatch": serialized } },
        )
        .await
        .map_err(guarded_error)?;
        if outcome == TransitionOutcome::Applied
            && self
                .sandboxes
                .find_one(predicate)
                .projection(doc! { "_id": 1 })
                .session(&mut *session)
                .await
                .map_err(ApplyError::Driver)?
                .is_none()
        {
            // The guarded write may wait behind another operation until the
            // lease or execution budget expires. Roll back its staged payload.
            return Err(conflict());
        }
        Ok(outcome)
    }

    /// Admit Op 7 alongside the caller's receipt, after its authorization and
    /// release checks. The caller owns the transaction and any post-commit wake.
    pub(in crate::store) async fn admit_same_image_revive(
        &self,
        session: &mut ClientSession,
        expected: &Sandbox,
        request: SameImageRevive<'_>,
    ) -> Result<(Sandbox, ActiveOpLease), ApplyError> {
        let row = self
            .read_retained_admission(session, expected, AdmissionRequest::Revive)
            .await?;
        let image = expected
            .retained_runtime_binding()
            .map(|binding| binding.runtime_version.as_str())
            .ok_or_else(conflict)?;
        if image.is_empty()
            || request.pending_followup_update.is_some_and(|target| {
                target.is_empty()
                    || target == image
                    || request.cause != SandboxReviveCause::ExplicitRequest
            })
        {
            return Err(conflict());
        }
        let saved_generation = match row.get("runtime_generation") {
            None | Some(Bson::Null) => 0,
            Some(Bson::Int32(value)) => u64::try_from(*value)
                .map_err(|_| corrupt("negative Sandbox runtime generation".into()))?,
            Some(Bson::Int64(value)) => u64::try_from(*value)
                .map_err(|_| corrupt("negative Sandbox runtime generation".into()))?,
            Some(_) => return Err(corrupt("invalid Sandbox runtime generation".into())),
        };
        let generation = saved_generation
            .max(expected.lifecycle.runtime_generation_high_water)
            .checked_add(1)
            .ok_or_else(conflict)?;
        let mut next = expected.clone();
        next.begin_revive(request.cause, request.at.into())
            .map_err(|_| conflict())?;
        // The embedded aggregate still validates against the historical shape.
        // The Op 7 lease is the sole dispatcher authority for this admission.
        next.work.step = SandboxWorkStep::None;
        next.lifecycle.runtime_generation_high_water = generation;
        let mut fields = retained_operation_fields(&row, &next, request.owner_epoch)?;
        fields.insert(
            "runtime_generation",
            signed(generation, "runtime generation").map_err(corrupt)?,
        );
        fields.insert("runtime_image", image);
        if let Some(target) = request.pending_followup_update {
            fields.insert("pending_followup_update", target);
        }
        let lease = self
            .retained_successor(
                &row,
                MajorOpKind::ReviveSandbox,
                request.operation_id,
                request.owner_member,
            )
            .await?;
        self.stage_retained_operation(session, expected, &next, &lease, fields)
            .await?;
        Ok((next, lease))
    }

    async fn read_retained_admission(
        &self,
        session: &mut ClientSession,
        expected: &Sandbox,
        request: AdmissionRequest<'_>,
    ) -> Result<Document, ApplyError> {
        let row = self
            .sandboxes
            .find_one(doc! { "_id": expected.id.as_str(), "owner": expected.owner.as_str() })
            .session(session)
            .await
            .map_err(ApplyError::Driver)?
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
        let current = read_sandbox(&row).map_err(ApplyError::Domain)?;
        let status = row
            .get("status")
            .cloned()
            .and_then(|value| bson::deserialize_from_bson::<SandboxStatus>(value).ok());
        if current != *expected
            || status.is_none_or(|status| {
                admit(AdmissionState::new(status), request) != AdmissionDecision::Admit
            })
            || row.contains_key("channel_reuse_cleanup_execution")
            || row
                .get("pending_followup_update")
                .is_some_and(|value| value != &Bson::Null)
        {
            return Err(conflict());
        }
        Ok(row)
    }

    async fn retained_successor(
        &self,
        row: &Document,
        kind: MajorOpKind,
        id: &str,
        member: &str,
    ) -> Result<ActiveOpLease, ApplyError> {
        let previous = match row.get("op_lease") {
            None | Some(Bson::Null) => None,
            Some(value) => Some(
                bson::deserialize_from_bson::<ActiveOpLease>(value.clone())
                    .map_err(|error| corrupt(error.to_string()))?,
            ),
        };
        let now = self
            .client
            .database("admin")
            .run_command(doc! { "hello": 1 })
            .await
            .map_err(ApplyError::Driver)?
            .get_datetime("localTime")
            .map_err(|error| corrupt(error.to_string()))?
            .timestamp_millis();
        ActiveOpLease::successor(previous.as_ref(), id.into(), kind, member.into(), now)
            .ok_or_else(conflict)
    }

    async fn stage_retained_operation(
        &self,
        session: &mut ClientSession,
        previous: &Sandbox,
        next: &Sandbox,
        lease: &ActiveOpLease,
        fields: Document,
    ) -> Result<(), ApplyError> {
        let lease_document =
            bson::serialize_to_document(lease).map_err(|error| corrupt(error.to_string()))?;
        match preempt_with_fence(
            &self.sandboxes,
            session,
            next.id.as_str(),
            lease_document,
            doc! {
                "$set": fields,
                "$unset": {
                    "op_retry_at_ms": "",
                    "op_rollback_cause": "",
                    "op_committed_phase": "",
                    "op_revive_dispatch": "",
                },
            },
        )
        .await
        .map_err(guarded_error)?
        {
            PreemptionOutcome::Applied { fence } if fence == lease.op_fence => {
                crate::store::sandbox_usage::save::record_saved(
                    self,
                    session,
                    next,
                    previous.revision,
                )
                .await?;
                crate::store::sandbox_events::append_in_transaction(
                    self,
                    session,
                    &next.id,
                    next.updated_at.clone(),
                    SandboxEventKind::StatusChanged {
                        from: previous.status,
                        to: next.status,
                    },
                )
                .await?;
                tracing::debug!(
                    sandbox_id = %next.id,
                    operation_id = %lease.op_id,
                    operation = ?lease.op_kind,
                    fence,
                    generation = next.lifecycle.runtime_generation_high_water,
                    "staged retained Sandbox operation"
                );
                Ok(())
            }
            PreemptionOutcome::Applied { .. } => Err(corrupt(
                "retained operation fence disagrees with admission".into(),
            )),
            PreemptionOutcome::StaleFence | PreemptionOutcome::Superseded => Err(conflict()),
        }
    }
}

fn retained_operation_fields(
    row: &Document,
    next: &Sandbox,
    owner_epoch: u64,
) -> Result<Document, ApplyError> {
    let claim = next
        .lifecycle
        .home
        .as_ref()
        .filter(|home| !home.released && home.receipt.is_some())
        .and_then(|home| home.native_pool.as_ref())
        .filter(|native| !native.cleaned && native.cleanup.is_none())
        .and_then(|native| native.claim.as_ref())
        .ok_or_else(conflict)?;
    let shard_id = i32::from(layer2_core::sandbox_shard_id(next.id.as_str()));
    if row
        .get("shard_id")
        .is_some_and(|value| value != &Bson::Null && !numeric_matches(value, i64::from(shard_id)))
    {
        return Err(corrupt("Sandbox shard disagrees with its identity".into()));
    }
    let epoch = signed(owner_epoch, "owner epoch").map_err(corrupt)?;
    if epoch == 0
        || row
            .get("owner_epoch")
            .is_some_and(|value| !numeric_matches(value, epoch))
    {
        return Err(conflict());
    }
    let mut fields = sandbox_replacement_fields(next).map_err(ApplyError::Domain)?;
    fields.insert("shard_id", shard_id);
    fields.insert("owner_epoch", epoch);
    fields.insert("op_attempt", 0_i64);
    // The retained claim remains the allocation authority until the worker
    // observes the exact controller belonging to the admitted operation.
    fields.insert(
        "op_quiescence_target",
        doc! {
            "kind": "allocation",
            "allocation_id": next.id.as_str(),
            "claim": { "uid": &claim.uid, "resource_version": &claim.resource_version },
            "controller": Bson::Null,
        },
    );
    Ok(fields)
}

fn numeric_matches(value: &Bson, expected: i64) -> bool {
    match value {
        Bson::Int32(value) => i64::from(*value) == expected,
        Bson::Int64(value) => *value == expected,
        _ => false,
    }
}

fn guarded_error(error: GuardedWriteError) -> ApplyError {
    match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(message) => corrupt(message),
    }
}

fn conflict() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}

fn corrupt(message: String) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(message))
}

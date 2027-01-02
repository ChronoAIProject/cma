//! Persist recovery proof and the new numbered operation under the same parent CAS.
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{
    apply_unpublished_runtime_recovery, RuntimeBinding, SandboxUnpublishedRecoveryMutation,
    SandboxUnpublishedRecoveryRequest, SandboxUnpublishedRecoverySnapshot,
};
use layer2_core::DeterministicKeyTree;
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::ClientSession;

use super::executing_home_recovery::rules::next_recovery_admission_generation;
use super::records::signed;
use super::sandbox_records::{sandbox_replacement_fields, SandboxRowSchema};
use crate::agent_access_requests::worker_rules::exactly_one_match;
use crate::sandbox_transactions::ApplyError;
use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};

pub mod rules;
use rules::{recovery_evidence, recovery_parent, RecoveryEvidence};

/// Where the recovery runs, and the server time its lease starts at.
pub struct RecoveryPlacement {
    pub shard: u16,
    pub member: String,
    pub now_ms: i64,
}

/// The image update target of an admitted recovery.
pub struct RecoveryTarget<'a> {
    pub operation: &'a ActiveOpLease,
    pub target_image: &'a str,
    pub original: &'a RuntimeBinding,
    pub generation: u64,
}

/// Row encodings whose owners are not in Core Store yet.
#[derive(Clone, Copy)]
pub struct RecoveryEncoding {
    pub rows: SandboxRowSchema,
    /// Accept every supported envelope in a Sandbox filter.
    pub query: fn(Document) -> Document,
    /// Turn replacement fields into the update that keeps a renewed lease.
    pub replacement: fn(Document) -> Vec<Document>,
    /// Encode the image update target.
    pub target: fn(RecoveryTarget<'_>) -> Result<Document, bson::error::Error>,
}

// formal: no decision — Name a value that cannot be stored.
fn corrupt(message: String) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(message))
}

impl CoreStore {
    // formal: core — Admit the recovery only on the exact captured parent, and before its new lease ends. | sandbox_storage::unpublished_recovery_admission::rules::recovery_parent
    pub async fn admit_unpublished_recovery(
        &self,
        current: &SandboxUnpublishedRecoverySnapshot,
        request: &SandboxUnpublishedRecoveryRequest,
        last_seq: u64,
        placement: RecoveryPlacement,
        encoding: RecoveryEncoding,
        session: &mut ClientSession,
    ) -> Result<SandboxUnpublishedRecoveryMutation, ApplyError> {
        let parent = &current.sandbox;
        let op_id =
            DeterministicKeyTree::new(parent.id.as_str(), "unpublished-recovery", parent.revision)
                .supervisor_operation_key("update.admit_unpublished_recovery")
                .to_string();
        let lease = ActiveOpLease::successor(
            parent.operation_lease(),
            op_id,
            MajorOpKind::UpdateSandboxImage,
            placement.member,
            placement.now_ms,
        )
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
        let mutation = apply_unpublished_runtime_recovery(current, request, lease.clone())
            .map_err(ApplyError::Domain)?;
        let mut fields = sandbox_replacement_fields(&mutation.sandbox, encoding.rows)
            .map_err(ApplyError::Domain)?;
        let lifecycle = &mutation.sandbox.lifecycle;
        let RecoveryEvidence {
            runtime: original,
            claim,
            generation,
        } = recovery_evidence(
            lifecycle.suspended_runtime.as_deref(),
            lifecycle
                .home
                .as_deref()
                .map(|home| home.retained_native_claim())
                .transpose()
                .map_err(ApplyError::Domain)?
                .flatten(),
            next_recovery_admission_generation(lifecycle.runtime_generation_high_water),
        )
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
        let target = RecoveryTarget {
            operation: &lease,
            target_image: &request.target_runtime_version,
            original,
            generation,
        };
        fields.extend(doc! {
        "op_lease": bson::serialize_to_document(&lease).map_err(|err| corrupt(err.to_string()))?,
        "rollback_image": &original.runtime_version,
        "runtime_image": &original.runtime_version,
        "runtime_generation": signed(generation, "recovery runtime generation").map_err(corrupt)?,
        "op_attempt": 0_i64,
        "shard_id": i32::from(placement.shard),
        "op_image_update_target": (encoding.target)(target).map_err(|err| corrupt(err.to_string()))?,
        "op_quiescence_target": {
            "kind": "allocation",
            "allocation_id": parent.id.as_str(),
            "claim": { "uid": &claim.uid, "resource_version": &claim.resource_version },
            "controller": Bson::Null,
        },
    });
        let mut update = (encoding.replacement)(fields);
        update.push(
            doc! { "$unset": ["op_retry_at_ms", "op_rollback_cause", "op_committed_phase",
            "op_terminal_result", "op_image_update_rollback", "op_image_update_target_dispatch",
            "op_image_update_anchor_dispatch", "op_image_update_suspend_original",
            "op_image_update_suspend_rollback_source", "op_image_update_start_target",
            "op_image_update_suspend_target", "op_image_update_start_anchor",
            "op_image_update_suspend_anchor"] },
        );
        let predecessor = parent
            .operation_lease()
            .map(bson::serialize_to_bson)
            .transpose()
            .map_err(|err| corrupt(err.to_string()))?
            .unwrap_or(Bson::Null);
        let plan = recovery_parent(
            parent.id.as_str(),
            parent.status.as_str(),
            predecessor,
            signed(parent.revision, "recovery Sandbox revision").map_err(corrupt)?,
            signed(last_seq, "recovery Sandbox event sequence").map_err(corrupt)?,
            lease.lease_until_ms,
        );
        let result = self
            .sandboxes()
            .update_one(
                (encoding.query)(doc! {
                    "_id": plan.id, "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                    "status": plan.status,
                    "op_lease": plan.predecessor,
                    "channel_reuse_cleanup_execution": { "$exists": false },
                    "channel_retirement_finalization": { "$exists": false },
                    "revision": plan.revision,
                    "last_seq": plan.last_seq,
                    "$expr": { "$lt": [{ "$toLong": "$$NOW" }, plan.before_ms] },
                }),
                update,
            )
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        if !exactly_one_match(result.matched_count) {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        Ok(mutation)
    }
}

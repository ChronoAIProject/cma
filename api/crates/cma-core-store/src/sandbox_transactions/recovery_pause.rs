//! The Pause that follows an image update in the same transaction.

use super::operation_completion_rules::{handoff_dispatch, handoff_fence, HandoffDispatch};
use super::{conflict, corrupt, ApplyError};
use cma_kit_mongo::signed;
use cma_operation_runner::fenced_timeout::{OperationContext, QuiescenceProof, RollbackCause};
use layer2_core::sandbox::SandboxRecoveryPause;
use mongodb::bson::{doc, serialize_to_bson, Bson, Document};
use serde::Serialize;

/// The stored dispatch of the target image.
pub const TARGET_DISPATCH: &str = "op_image_update_target_dispatch";
/// The stored dispatch of the anchor image after a rollback.
pub const ANCHOR_DISPATCH: &str = "op_image_update_anchor_dispatch";

/// The published image update that a Pause follows.
pub struct RecoveryPauseHandoff<'a, D> {
    pub generation: u64,
    pub runtime_id: &'a str,
    pub boot_id: &'a str,
    pub dispatch_sha256: &'a str,
    pub dispatch: &'a D,
    pub receipt_sha256: &'a str,
    pub rollback: Option<(&'a QuiescenceProof, RollbackCause)>,
}

/// The exact receipt of an image update and of the Pause that follows it.
#[derive(Debug, Clone, PartialEq)]
pub struct RecoveryPauseReceipt(pub(super) Document);

impl RecoveryPauseReceipt {
    // formal: no decision — Give the predicate of the receipt.
    pub fn into_predicate(self) -> Document {
        self.0
    }
}

// formal: blocked — Encode one stored value. | BSON and Serde | No choice here. The error keeps its text. | sandbox_operation_completion::a_rolled_back_update_needs_its_own_proof
fn encode<T: Serialize>(item: &T) -> Result<Bson, ApplyError> {
    serialize_to_bson(item).map_err(corrupt)
}

// formal: blocked — Derive the key of the Pause from the update. | SHA-256 key tree | No choice here. The key tree names the action. | sandbox_operation_completion::a_pause_receipt_names_the_next_fence
pub fn recovery_pause_key(ctx: &OperationContext) -> String {
    ctx.keys()
        .supervisor_operation_key("update.recovery_resume_pause")
        .to_string()
}

// formal: core — Name the Pause by its key, the next fence and its notice. | sandbox_transactions::operation_completion_rules::handoff_fence
pub fn recovery_pause_identity(
    ctx: &OperationContext,
    pause: &SandboxRecoveryPause,
) -> Result<Document, ApplyError> {
    let next = handoff_fence(ctx.lease.op_fence).ok_or_else(conflict)?;
    Ok(doc! {
        "operation_id": recovery_pause_key(ctx),
        "origin_fence": signed(next, "successor Pause fence").map_err(corrupt)?,
        "notice": &pause.notice,
    })
}

/// Qualify the exact Op 8 receipt and its deterministic Pause successor.
/// The Pause lease may already have renewed or been taken over.
// formal: core — Bind the published update, its proved dispatch and the next fence into one receipt. | sandbox_transactions::operation_completion_rules::handoff_dispatch
pub fn recovery_pause_replay<D: Serialize>(
    ctx: &OperationContext,
    update: RecoveryPauseHandoff<'_, D>,
    expected_pause: Option<&SandboxRecoveryPause>,
) -> Result<RecoveryPauseReceipt, ApplyError> {
    let number = |value| signed(value, "recovery Pause fence or generation").map_err(corrupt);
    let fence = number(ctx.lease.op_fence)?;
    let next = number(handoff_fence(ctx.lease.op_fence).ok_or_else(conflict)?)?;
    let mut filter = doc! {
        "_id": ctx.resource_id(),
        "op_image_update_result.operation_id": &ctx.lease.op_id,
        "op_image_update_result.origin_fence": number(ctx.lease.originating_fence())?,
        "op_image_update_result.write_fence": fence,
        "op_image_update_result.owner_epoch": number(ctx.owner_epoch)?,
        "op_image_update_result.target_deadline_at_ms": ctx.lease.deadline_at_ms,
        "op_image_update_result.generation": number(update.generation)?,
        "op_image_update_result.runtime_id": update.runtime_id,
        "op_image_update_result.boot_id": update.boot_id,
        "op_image_update_result.dispatch_sha256": update.dispatch_sha256,
        "op_image_update_result.receipt_sha256": update.receipt_sha256,
        "op_image_update_result.rollback": update.rollback.is_some(),
        "op_image_update_result.recovery_pause.operation_id": recovery_pause_key(ctx),
        "op_image_update_result.recovery_pause.origin_fence": next,
        "op_lease.op_kind": "pause_sandbox",
        "op_lease.op_id": recovery_pause_key(ctx),
    };
    let dispatch = encode(update.dispatch)?;
    match handoff_dispatch(update.rollback, |(proof, _)| proof.matches(ctx)).ok_or_else(conflict)? {
        HandoffDispatch::Target => {
            filter.insert(TARGET_DISPATCH, dispatch);
        }
        HandoffDispatch::Anchor((proof, cause)) => {
            filter.insert(ANCHOR_DISPATCH, dispatch);
            filter.insert(
                "op_image_update_result.recovery_rollback_cause",
                encode(&cause)?,
            );
            filter.insert(
                "op_image_update_result.recovery_rollback_proof",
                encode(proof.observation())?,
            );
        }
    }
    let mut exact = exact_terms(&filter);
    exact.extend([
        doc! { "$eq": [{"$type": "$op_lease"}, "object"] },
        doc! { "$in": [{"$type": "$op_lease.op_fence"}, ["int", "long"]] },
        doc! { "$gte": ["$op_lease.op_fence", next] },
        doc! { "$in": [{"$type": "$op_lease.admitted_fence"}, ["missing", "null", "int", "long"]] },
        doc! { "$eq": [{"$ifNull": ["$op_lease.admitted_fence", "$op_lease.op_fence"]}, next] },
        doc! { "$in": ["$status", ["pausing", "paused", "active"]] },
        doc! { "$eq": [{"$type": "$op_image_update_result.recovery_pause"}, "object"] },
        doc! { "$in": [{"$type": "$op_image_update_result.recovery_pause.notice"}, ["string", "null"]] },
    ]);
    if let Some(pause) = expected_pause {
        exact.push(doc! { "$eq": ["$op_image_update_result.recovery_pause", {"$literal": recovery_pause_identity(ctx, pause)?}] });
    }
    filter.insert("$expr", doc! { "$and": exact });
    Ok(RecoveryPauseReceipt(filter))
}

// formal: blocked — Compare each field without BSON coercion, and require a stored integer for an integer. | BSON | The type of the value selects the type check. | sandbox_operation_completion::a_pause_receipt_names_the_next_fence
fn exact_terms(filter: &Document) -> Vec<Document> {
    let mut exact = Vec::new();
    for (field, value) in filter {
        let path = format!("${field}");
        if matches!(value, Bson::Int64(_)) {
            exact.push(doc! { "$in": [{"$type": &path}, ["int", "long"]] });
        }
        exact.push(doc! { "$eq": [path, {"$literal": value.clone()}] });
    }
    exact
}

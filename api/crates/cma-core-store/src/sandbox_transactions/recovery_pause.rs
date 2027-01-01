//! The Pause that follows an image update in the same transaction.

use super::operation_completion_rules::{handoff_dispatch, handoff_fence, HandoffDispatch};
use super::recovery_pause_rules::{
    literal_needs_integer, successor_terms, LiteralKind, SuccessorTerm, UpdateWrite,
};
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

/// The stored result of an image update.
const UPDATE_RESULT: &str = "op_image_update_result.";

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

/// The exact Pause that follows one published image update, with the results
/// of the update that it names. Only its own prepared update takes it over.
pub struct RecoveryPauseSuccessor {
    resource_id: String,
    fence: u64,
    rolled_back: bool,
    results: Document,
    predicate: Document,
}

impl RecoveryPauseSuccessor {
    // formal: no decision — Name the Sandbox and the fence of the update.
    pub(super) fn update(&self) -> UpdateWrite<'_> {
        UpdateWrite {
            resource_id: &self.resource_id,
            fence: self.fence,
        }
    }

    // formal: no decision — Say whether the update was rolled back.
    pub(super) fn rolled_back(&self) -> bool {
        self.rolled_back
    }

    // formal: no decision — Borrow the results that the Pause names.
    pub(super) fn results(&self) -> &Document {
        &self.results
    }

    // formal: no decision — Give the predicate of the settled Pause.
    pub fn into_predicate(self) -> Document {
        self.predicate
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

/// Find any Pause that continues the published update, for a caller whose
/// fence is already stale. It never settles a prepared write.
// formal: blocked — Ask for no recorded Pause in particular. | BSON and Serde | No choice here. successor_terms leaves out the recorded Pause. | sandbox_recovery_pause::a_later_holder_still_continues_the_update
pub fn recovery_pause_lookup<D: Serialize>(
    ctx: &OperationContext,
    update: RecoveryPauseHandoff<'_, D>,
) -> Result<Document, ApplyError> {
    pause_predicate(ctx, &update, None)
}

/// Build the receipt of the Pause that this update hands over to.
// formal: blocked — Keep every update result that the receipt names, and the whole Pause. | BSON | No choice here. sandbox_transactions::recovery_pause_rules::handoff_results says which results must be there, and a missing one is refused. | sandbox_recovery_pause::a_pause_follows_only_its_own_update
pub fn recovery_pause_successor<D: Serialize>(
    ctx: &OperationContext,
    update: RecoveryPauseHandoff<'_, D>,
    pause: &SandboxRecoveryPause,
) -> Result<RecoveryPauseSuccessor, ApplyError> {
    let identity = recovery_pause_identity(ctx, pause)?;
    let predicate = pause_predicate(ctx, &update, Some(identity.clone()))?;
    let mut results: Document = predicate
        .iter()
        .filter_map(|(field, value)| Some((field.strip_prefix(UPDATE_RESULT)?, value)))
        .map(|(result, value)| (result.to_owned(), value.clone()))
        .collect();
    results.insert("recovery_pause", identity);
    Ok(RecoveryPauseSuccessor {
        resource_id: ctx.resource_id().to_owned(),
        fence: ctx.lease.op_fence,
        rolled_back: update.rollback.is_some(),
        results,
        predicate,
    })
}

/// Qualify the exact Op 8 receipt and its deterministic Pause successor.
/// The Pause lease may already have renewed or been taken over.
// formal: core — Bind the published update, its proved dispatch and the next fence into one receipt. | BSON | successor_terms names the conditions on the stored Pause. | sandbox_transactions::operation_completion_rules::handoff_dispatch
fn pause_predicate<D: Serialize>(
    ctx: &OperationContext,
    update: &RecoveryPauseHandoff<'_, D>,
    expected: Option<Document>,
) -> Result<Document, ApplyError> {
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
    exact.extend(successor_terms(next, expected).into_iter().map(stored_term));
    filter.insert("$expr", doc! { "$and": exact });
    Ok(filter)
}

// formal: blocked — Compare each field without BSON coercion. | BSON | Decided by sandbox_transactions::recovery_pause_rules::literal_needs_integer. | sandbox_recovery_pause::only_a_stored_integer_equals_a_fence
pub(crate) fn exact_terms(filter: &Document) -> Vec<Document> {
    let mut exact = Vec::new();
    for (field, value) in filter {
        let path = format!("${field}");
        if literal_needs_integer(literal_kind(value)) {
            exact.push(doc! { "$in": [{"$type": &path}, ["int", "long"]] });
        }
        exact.push(doc! { "$eq": [path, {"$literal": value.clone()}] });
    }
    exact
}

// formal: blocked — Write one condition as an aggregation term. | BSON | Decided by sandbox_transactions::recovery_pause_rules::successor_terms. | sandbox_recovery_pause::a_later_holder_still_continues_the_update
fn stored_term(term: SuccessorTerm<Document>) -> Document {
    let kind = |field| doc! { "$type": format!("${field}") };
    match term {
        SuccessorTerm::Object(field) => doc! { "$eq": [kind(field), "object"] },
        SuccessorTerm::Stored(field, kinds) => doc! { "$in": [kind(field), kinds] },
        SuccessorTerm::FenceFrom(fence) => doc! { "$gte": ["$op_lease.op_fence", fence] },
        SuccessorTerm::FirstFence(fence) => {
            doc! { "$eq": [{"$ifNull": ["$op_lease.admitted_fence", "$op_lease.op_fence"]}, fence] }
        }
        SuccessorTerm::Status(states) => doc! { "$in": ["$status", states] },
        SuccessorTerm::Pause(pause) => {
            doc! { "$eq": ["$op_image_update_result.recovery_pause", {"$literal": pause}] }
        }
    }
}

// formal: blocked — Name the BSON type of one value. | BSON | Decided by sandbox_transactions::recovery_pause_rules::literal_needs_integer. | sandbox_recovery_pause::only_a_stored_integer_equals_a_fence
pub fn literal_kind(value: &Bson) -> LiteralKind {
    match value {
        Bson::Double(_) => LiteralKind::Double,
        Bson::String(_) => LiteralKind::String,
        Bson::Array(_) => LiteralKind::Array,
        Bson::Document(_) => LiteralKind::Document,
        Bson::Boolean(_) => LiteralKind::Boolean,
        Bson::Null => LiteralKind::Null,
        Bson::RegularExpression(_) => LiteralKind::RegularExpression,
        Bson::JavaScriptCode(_) => LiteralKind::JavaScriptCode,
        Bson::JavaScriptCodeWithScope(_) => LiteralKind::JavaScriptCodeWithScope,
        Bson::Int32(_) => LiteralKind::Int32,
        Bson::Int64(_) => LiteralKind::Int64,
        Bson::Timestamp(_) => LiteralKind::Timestamp,
        Bson::Binary(_) => LiteralKind::Binary,
        Bson::ObjectId(_) => LiteralKind::ObjectId,
        Bson::DateTime(_) => LiteralKind::DateTime,
        Bson::Symbol(_) => LiteralKind::Symbol,
        Bson::Decimal128(_) => LiteralKind::Decimal128,
        Bson::Undefined => LiteralKind::Undefined,
        Bson::MaxKey => LiteralKind::MaxKey,
        Bson::MinKey => LiteralKind::MinKey,
        Bson::DbPointer(_) => LiteralKind::DbPointer,
    }
}

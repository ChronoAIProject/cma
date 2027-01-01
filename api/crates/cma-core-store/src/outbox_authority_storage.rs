//! Stored evidence that a claimed cleanup debt reads and keeps.
//!
//! These reads run outside a transaction, as the cleanup worker always did.
//! The claim filter admits a write only while the exact claim is unexpired by
//! the server's clock.

use futures_util::StreamExt as _;
use mongodb::{
    bson::{doc, Bson, Document},
    Collection,
};

use crate::outbox_debt_storage::WriterError;

pub mod rules;
use rules::sole_evidence;

const CHECKPOINTS: &str = "home_cleanup_checkpoints";

/// The stored status of the exact owner's Sandbox.
// formal: blocked — Read the status of the exact owner's Sandbox. | MongoDB driver | The driver call and its projection are outside the proof. | outbox_authority_storage::held_claim_reads_and_writes_only_its_own_row
pub async fn read_sandbox_status(
    sandboxes: &Collection<Document>,
    sandbox_id: &str,
    owner_id: &str,
) -> Result<Option<Document>, WriterError> {
    Ok(sandboxes
        .find_one(doc! {"_id": sandbox_id, "owner": owner_id})
        .projection(doc! {"status": 1})
        .await?)
}

/// The claim a cleanup worker holds, with the claim document it acquired.
pub struct HeldDebtClaim<'a> {
    pub debt_key: &'a str,
    pub revision: i64,
    pub member: &'a str,
    pub expires_at_ms: i64,
    pub acquired: Bson,
}

// formal: blocked — Encode the pending row, its exact claim and the server-time expiry. | BSON boundary | The MongoDB filter document is outside the proof. | outbox_authority_storage::claim_and_checkpoint_keep_their_stored_form
pub fn held_claim_filter(claim: HeldDebtClaim<'_>) -> Document {
    doc! {
        "_id": claim.debt_key, "status": cma_types::OutboxStatus::Pending.as_str(),
        "claim_revision": claim.revision,
        "claim.member": claim.member,
        "claim.expires_at_ms": claim.expires_at_ms,
        "$expr": {"$and": [
            {"$eq": ["$claim", {"$literal": claim.acquired}]},
            {"$gt": ["$claim.expires_at_ms", {"$toLong": "$$NOW"}]},
        ]},
    }
}

// formal: blocked — Read the row of the held claim. | MongoDB driver | The driver call is outside the proof. | outbox_authority_storage::held_claim_reads_and_writes_only_its_own_row
pub async fn read_held_debt(
    rows: &Collection<Document>,
    filter: Document,
) -> Result<Option<Document>, WriterError> {
    Ok(rows.find_one(filter).await?)
}

/// Find the one cleanup plan stored for this effect.
///
/// The caller's two readers keep their own refusals, and they run in the order
/// of the stored list. A second plan for the effect refuses before it is read.
// formal: core — Read the stored list in order and take the plan of this effect. | BSON boundary | The BSON list and the caller's two readers are outside the proof. | outbox_authority_storage::rules::sole_evidence
pub fn stored_cleanup_plan<T>(
    row: &Document,
    effect: &str,
    effect_of: impl for<'a> Fn(&'a Document) -> Result<&'a str, WriterError>,
    plan_of: impl Fn(&Document) -> Result<T, WriterError>,
) -> Result<Option<T>, WriterError> {
    let Some(entries) = row.get(CHECKPOINTS) else {
        return Ok(None);
    };
    let entries = entries
        .as_array()
        .ok_or(WriterError::Invalid("home cleanup checkpoints"))?;
    let mut found = None;
    for entry in entries {
        let entry = entry
            .as_document()
            .ok_or(WriterError::Invalid("home cleanup checkpoint"))?;
        if effect_of(entry)? != effect {
            continue;
        }
        let entry = sole_evidence(&found, entry)
            .ok_or(WriterError::Invalid("duplicate home cleanup checkpoint"))?;
        let plan = entry
            .get_document("plan")
            .map_err(|_| WriterError::Invalid("home cleanup plan"))?;
        found = Some(plan_of(plan)?);
    }
    Ok(found)
}

/// The filter and update that store a cleanup plan under the held claim. A
/// stored plan advances only from exactly that plan; a first plan is added only
/// while the effect has none.
// formal: blocked — Encode the exact stored predecessor, or its absence, and the observed plan. | BSON boundary | The MongoDB filter and update documents are outside the proof. | outbox_authority_storage::claim_and_checkpoint_keep_their_stored_form
pub fn cleanup_plan_write(
    claimed: Document,
    effect: &str,
    stored: Option<Document>,
    plan: Document,
) -> (Document, Document) {
    let mut filter = claimed;
    let mut change = Document::new();
    let operator = match stored {
        Some(stored) => {
            filter.insert(
                CHECKPOINTS,
                doc! {"$elemMatch": {"effect": effect, "plan": stored}},
            );
            change.insert(format!("{CHECKPOINTS}.$.plan"), plan);
            "$set"
        }
        None => {
            filter.insert(format!("{CHECKPOINTS}.effect"), doc! {"$ne": effect});
            change.insert(CHECKPOINTS, doc! {"effect": effect, "plan": plan});
            "$push"
        }
    };
    let mut update = Document::new();
    update.insert(operator, change);
    (filter, update)
}

// formal: blocked — Apply the write of the held claim and return the matched count. | MongoDB driver | The driver call is outside the proof. | outbox_authority_storage::held_claim_reads_and_writes_only_its_own_row
pub async fn write_held_debt(
    rows: &Collection<Document>,
    filter: Document,
    update: Document,
) -> Result<u64, WriterError> {
    Ok(rows.update_one(filter, update).await?.matched_count)
}

/// Read the owner's one Bot whose route names this connection, channel and
/// binding. A deleted Bot still counts.
// formal: core — Read at most two Bots of the exact route and take the only one. | driver boundary | The BSON filter and the driver cursor are outside the proof. | outbox_authority_storage::rules::sole_evidence
pub async fn read_channel_bot(
    bots: &Collection<Document>,
    owner_id: &str,
    connection_ref: &str,
    channel_id: &str,
    binding_id: &str,
) -> Result<Option<Document>, WriterError> {
    let mut rows = bots
        .find(doc! {
            "owner": owner_id,
            "bot.request.connection_ref": connection_ref,
            "bot.resources.channel.channel_id": channel_id,
            "bot.resources.channel.binding_id": binding_id,
        })
        .limit(2)
        .await?;
    let mut found = None;
    while let Some(row) = rows.next().await.transpose()? {
        let row = sole_evidence(&found, row)
            .ok_or(WriterError::Invalid("duplicate stored channel route"))?;
        found = Some(row);
    }
    Ok(found)
}

/// Whether a live Bot of the owner, outside the retiring bindings, still uses
/// the connection. A Bot that is still being created counts.
// formal: blocked — Find any live Bot of the owner that uses the connection outside the retiring bindings. | MongoDB driver | The BSON filter and the driver call are outside the proof. | outbox_authority_storage::a_connection_is_shared_by_any_other_live_bot
pub async fn connection_shared(
    bots: &Collection<Document>,
    owner_id: &str,
    connection_ref: &str,
    retiring_bindings: &[String],
) -> Result<bool, WriterError> {
    Ok(bots
        .find_one(doc! {
            "owner": owner_id,
            "deleted": false,
            "bot.state": {"$ne": "deleted"},
            "bot.request.connection_ref": connection_ref,
            "bot.resources.channel.binding_id": {"$nin": retiring_bindings.to_vec()},
        })
        .projection(doc! {"_id": 1})
        .await?
        .is_some())
}

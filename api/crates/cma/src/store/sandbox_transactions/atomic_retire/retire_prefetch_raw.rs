//! Raw-BSON prefetch decoding and projection stages for sandbox retirement.

use std::collections::HashMap;

use mongodb::bson::{doc, Bson, Document, RawDocument, RawDocumentBuf};

use super::corrupt;
use crate::store::sandbox_transactions::ApplyError;

/// Strip large creation/warm-pool/profile fields never read by retirement seal,
/// `Sandbox::validate`, `SandboxView`, or `plan_lifecycle_events_for_sandbox`.
/// Preserves `warm_pool_v2_detached_authority`, `op_create_allocation_dispatch`,
/// and all pause/revive/image-update receipt sidecars read by retirement proofs.
pub(super) fn sandbox_projection_stage() -> Document {
    doc! { "$set": {
        "warm_pool_v2_claim_guard": "$$REMOVE",
        "op_create_workspace": "$$REMOVE",
        "op_create_workspace_lineage": "$$REMOVE",
        "op_create_additional_workspaces": "$$REMOVE",
        "op_create_provider_posts": "$$REMOVE",
        "op_create_home_dispatch": "$$REMOVE",
        "op_create_publication_session": "$$REMOVE",
        "op_create_publication_at": "$$REMOVE",
        "op_image_update_rollback": "$$REMOVE",
        "op_image_update_target_dispatch": "$$REMOVE",
        "record.profile.content.software_install_commands": "$$REMOVE",
        "record.profile.content.environment_variables": "$$REMOVE",
    } }
}

/// Single-document `$lookup` on `account_deletions` matching
/// `account_deletions::subject_erasing_filter(owner)` in the same snapshot tx.
pub(super) fn account_deletions_lookup(owner: &layer2_core::SubjectId) -> Document {
    doc! { "$lookup": {
        "from": crate::store::account_deletions::RECORDS,
        "pipeline": [
            { "$match": {
                "subject_hash": layer2_core::account_deletion::subject_hash(owner),
                "$or": [
                    { "active_subject_hash": { "$exists": true } },
                    { "status": { "$ne": "completed" } },
                    { "status": { "$type": "array" } },
                ],
            } },
            { "$project": { "_id": 1 } },
            { "$limit": 1_i64 },
        ],
        "as": "account_deletions",
    } }
}

/// Nested `$lookup` inside the `agents` subpipeline fetching at most two
/// untouched raw `agent_log` tail documents via `{ agent_id: 1, seq: 1 }`:
/// - Segmented or integrity-less agents seek past `MaxKey` (0 docs read).
/// - `head_seq == 0` seeks from `MinKey` (catches any entry, including negative `seq`).
/// - `head_seq > 0` seeks from `head_seq` (tight index bound, 1 doc when healthy).
pub(super) fn legacy_log_tail_lookup(agent_log_collection: &str) -> Document {
    let head_seq = "$agent_log_integrity_v1.head_seq";
    doc! { "$lookup": {
        "from": agent_log_collection,
        "localField": "_id",
        "foreignField": "agent_id",
        "let": {
            "min_seq": {
                "$cond": [
                    { "$or": [
                        { "$ne": [{ "$type": "$agent_log_format_v1" }, "missing"] },
                        { "$not": [{ "$in": [{ "$type": head_seq }, ["int", "long"]] }] },
                        { "$lt": [head_seq, 0_i64] },
                    ] },
                    { "$literal": Bson::MaxKey },
                    { "$cond": [
                        { "$gt": [head_seq, 0_i64] },
                        head_seq,
                        { "$literal": Bson::MinKey },
                    ] },
                ]
            },
        },
        "pipeline": [
            { "$match": { "$expr": { "$gte": ["$seq", "$$min_seq"] } } },
            { "$sort": { "seq": 1 } },
            { "$limit": 2_i64 },
        ],
        "as": "legacy_log_tail",
    } }
}

/// Build the union of `model_budget_reservations` `_id` keys needed for busy
/// sandboxes (unfinished commands and agents with an active turn). Evaluates to
/// `[]` on idle sandboxes so the following `$lookup` does zero index work.
pub(super) fn budget_keys_expr() -> Document {
    doc! {
        "$concatArrays": [
            { "$map": {
                "input": { "$filter": {
                    "input": "$unfinished_commands",
                    "as": "cmd",
                    "cond": { "$eq": [{ "$type": "$$cmd._id" }, "string"] },
                } },
                "as": "cmd",
                "in": { "$concat": ["command:", "$$cmd._id"] },
            } },
            { "$map": {
                "input": { "$filter": {
                    "input": "$agents",
                    "as": "ag",
                    "cond": { "$and": [
                        { "$eq": [{ "$type": "$$ag._id" }, "string"] },
                        { "$in": [
                            { "$type": "$$ag.record.conversation.active_turn" },
                            ["int", "long"],
                        ] },
                    ] },
                } },
                "as": "ag",
                "in": { "$concat": [
                    "turn:",
                    "$$ag._id",
                    ":",
                    { "$toString": "$$ag.record.conversation.active_turn" },
                ] },
            } },
        ]
    }
}

/// Decode the raw aggregation result into `(batch_doc, agents, legacy_log_tails)`
/// without round-tripping `legacy_log_tail` elements through `Document`, so
/// raw BSON bytes match `hash_raw(raw.as_bytes())` byte-for-byte.
pub(super) fn decode_raw_batch(
    raw_batch: &RawDocument,
) -> Result<
    (
        Document,
        Vec<Document>,
        HashMap<String, Vec<RawDocumentBuf>>,
    ),
    ApplyError,
> {
    let mut batch = Document::new();
    let mut agents = None;
    let mut tails = HashMap::new();
    for item in raw_batch.iter() {
        let (key, value) = item.map_err(corrupt)?;
        if key.as_str() == "agents" {
            let raw_agents = value
                .as_array()
                .ok_or_else(|| corrupt("invalid retirement prefetch agents"))?;
            let mut decoded_agents = Vec::new();
            for agent_item in raw_agents {
                let raw_agent = agent_item
                    .map_err(corrupt)?
                    .as_document()
                    .ok_or_else(|| corrupt("invalid retirement prefetch agent"))?;
                let mut agent_doc = Document::new();
                let mut agent_tails = None;
                for field in raw_agent.iter() {
                    let (field_key, field_value) = field.map_err(corrupt)?;
                    if field_key.as_str() == "legacy_log_tail" {
                        let raw_tails = field_value.as_array().ok_or_else(|| {
                            corrupt("invalid retirement prefetch legacy_log_tail")
                        })?;
                        let mut entries = Vec::new();
                        for tail_item in raw_tails {
                            let raw_log =
                                tail_item.map_err(corrupt)?.as_document().ok_or_else(|| {
                                    corrupt("invalid retirement prefetch legacy_log_tail entry")
                                })?;
                            entries.push(raw_log.to_owned());
                        }
                        agent_tails = Some(entries);
                    } else {
                        agent_doc.insert(
                            field_key.as_str(),
                            Bson::try_from(field_value).map_err(corrupt)?,
                        );
                    }
                }
                let agent_id = agent_doc
                    .get_str("_id")
                    .map_err(|_| corrupt("missing retirement prefetch agent _id"))?
                    .to_owned();
                let entries = agent_tails
                    .ok_or_else(|| corrupt("missing retirement prefetch legacy_log_tail"))?;
                tails.insert(agent_id, entries);
                decoded_agents.push(agent_doc);
            }
            agents = Some(decoded_agents);
        } else {
            batch.insert(key.as_str(), Bson::try_from(value).map_err(corrupt)?);
        }
    }
    let agents = agents.ok_or_else(|| corrupt("missing retirement prefetch agents"))?;
    Ok((batch, agents, tails))
}

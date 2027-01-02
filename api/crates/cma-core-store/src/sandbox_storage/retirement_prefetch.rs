//! Raw-BSON prefetch decoding and projection stages for sandbox retirement.

use std::collections::HashMap;

use mongodb::bson::{doc, Bson, Document, RawDocument, RawDocumentBuf};

use layer2_core::sandbox::store::SandboxStoreError;

pub mod rules;

use rules::{
    migrated_debt_matches, missing_evidence_text, prefetch_agent_evidence, prefetch_agent_field,
    prefetch_batch_evidence, prefetch_batch_field, AgentField, BatchField, MigratedDebtFence,
    MigratedDebtRow, MissingEvidence,
};

// formal: no decision — Project the BSON integer width, field presence and string key into sandbox_storage::retirement_prefetch::rules::migrated_debt_matches.
pub fn matches_migrated_debt(row: &Document, keys: &[String; 3], fence: i64) -> bool {
    let stored_fence = match row.get("op_fence") {
        Some(Bson::Int32(value)) => MigratedDebtFence::Int32(*value),
        Some(Bson::Int64(value)) => MigratedDebtFence::Int64(*value),
        _ => MigratedDebtFence::Other,
    };
    migrated_debt_matches(
        MigratedDebtRow {
            fence: stored_fence,
            op_id_present: row.contains_key("op_id"),
            resource_id_present: row.contains_key("resource_id"),
            resource_kind_present: row.contains_key("resource_kind"),
            key: row.get_str("_id").ok(),
        },
        keys.each_ref().map(String::as_str),
        fence,
    )
}

/// Strip creation and warm-pool fields unused by retirement. The full profile
/// snapshot is needed to verify the original admission fingerprint.
/// Preserves `warm_pool_v2_detached_authority`, `op_create_allocation_dispatch`,
/// and all pause/revive/image-update receipt sidecars read by retirement proofs.
// formal: blocked — Encode the original fixed list of removed fields. | BSON document builder | The builder takes no decision. | retirement_prefetch::prefetch_stages_keep_their_original_terms
pub fn sandbox_projection_stage() -> Document {
    doc! { "$set": {
        "warm_pool_v2_claim_guard": "$$REMOVE",
        "op_create_workspace": "$$REMOVE",
        "op_create_workspace_lineage": "$$REMOVE",
        "op_create_additional_workspaces": "$$REMOVE",
        "op_create_provider_posts": "$$REMOVE",
        "op_create_publication_session": "$$REMOVE",
        "op_create_publication_at": "$$REMOVE",
        "op_image_update_rollback": "$$REMOVE",
        "op_image_update_target_dispatch": "$$REMOVE",
    } }
}

/// Nested `$lookup` inside the `agents` subpipeline fetching at most two
/// untouched raw `agent_log` tail documents via `{ agent_id: 1, seq: 1 }`:
/// - Segmented or integrity-less agents seek past `MaxKey` (0 docs read).
/// - `head_seq == 0` seeks from `MinKey` (catches any entry, including negative `seq`).
/// - `head_seq > 0` seeks from `head_seq` (tight index bound, 1 doc when healthy).
// formal: blocked — Encode the original log tail lookup and its fixed limit. | BSON document builder | The server evaluates the expression. The tail it returns is judged by sandbox_storage::retirement_prefetch::rules::prefetch_agent_evidence. | retirement_prefetch::prefetch_stages_keep_their_original_terms
pub fn legacy_log_tail_lookup(agent_log_collection: &str) -> Document {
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
// formal: blocked — Encode the original budget key expression. | BSON document builder | The server evaluates the expression over the rows of the same command. | retirement_prefetch::prefetch_stages_keep_their_original_terms
pub fn budget_keys_expr() -> Document {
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
// formal: blocked — Read each raw BSON field in order and route it using the verified field and evidence rules. | RawDocument iterator and BSON codec | Decided by sandbox_storage::retirement_prefetch::rules::prefetch_batch_field, sandbox_storage::retirement_prefetch::rules::prefetch_agent_field, sandbox_storage::retirement_prefetch::rules::prefetch_agent_evidence and sandbox_storage::retirement_prefetch::rules::prefetch_batch_evidence. | retirement_prefetch::raw_prefetch_keeps_log_tail_bytes_and_refusal_order
pub fn decode_raw_batch(
    raw_batch: &RawDocument,
) -> Result<
    (
        Document,
        Vec<Document>,
        HashMap<String, Vec<RawDocumentBuf>>,
    ),
    SandboxStoreError,
> {
    let mut batch = Document::new();
    let mut agents = None;
    let mut tails = HashMap::new();
    for item in raw_batch.iter() {
        let (key, value) = item.map_err(corrupt)?;
        if prefetch_batch_field(key.as_str()) == BatchField::Agents {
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
                    if prefetch_agent_field(field_key.as_str()) == AgentField::LogTails {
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
                let agent_id = agent_doc.get_str("_id").ok().map(str::to_owned);
                let (agent_id, entries) =
                    prefetch_agent_evidence(agent_id, agent_tails).map_err(missing)?;
                tails.insert(agent_id, entries);
                decoded_agents.push(agent_doc);
            }
            agents = Some(decoded_agents);
        } else {
            batch.insert(key.as_str(), Bson::try_from(value).map_err(corrupt)?);
        }
    }
    let agents = prefetch_batch_evidence(agents).map_err(missing)?;
    Ok((batch, agents, tails))
}

// formal: core — Name the missing evidence in its original error text. | sandbox_storage::retirement_prefetch::rules::missing_evidence_text
fn missing(evidence: MissingEvidence) -> SandboxStoreError {
    let text = missing_evidence_text(evidence);
    corrupt(text)
}

// formal: blocked — Keep the original error text in a corrupt-record error. | Display | No choice here. The text is passed on unchanged. | retirement_prefetch::raw_prefetch_keeps_log_tail_bytes_and_refusal_order
fn corrupt(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Corrupt(error.to_string())
}

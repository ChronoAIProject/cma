//! Projection and segmented-log `$lookup` stages for batched reservation reads.
use mongodb::bson::{doc, Bson, Document};

pub mod rules;

use rules::{witnesses, Witness};

/// Drop unused claim and operation metadata. The full profile is part of the
/// admission fingerprint checked by `read_sandbox`.
// formal: blocked — mongodb::bson::doc! encodes the unchanged unused-field projection.
pub fn sandbox_projection_stage() -> Document {
    doc! { "$set": {
        "warm_pool_v2_claim_guard": "$$REMOVE",
        "op_terminal_result": "$$REMOVE",
        "op_image_update_result": "$$REMOVE",
        "op_image_update_target": "$$REMOVE",
        "op_image_update_rollback": "$$REMOVE",
        "op_image_update_target_dispatch": "$$REMOVE",
        "op_committed_phase": "$$REMOVE",
    } }
}

// formal: core — Encode the six bounded MongoDB lookups in the verified witness order. | reservation_snapshot_witnesses::rules::witnesses
pub fn lookup_segmented_evidence(
    pipeline: &mut Vec<Document>,
    active_log_proofs: bool,
    agent_id: &str,
    segments: &str,
    log: &str,
) {
    let head_int_type = |var: &str| doc! { "$in": [{ "$type": var }, ["int", "long"]] };
    // Keep the sequence comparison directly indexable. A missing or malformed
    // head has no upper-range witness because no BSON value exceeds MaxKey.
    let last = doc! { "$cond": [
        head_int_type("$log_head.last_seq"), "$log_head.last_seq", Bson::MaxKey,
    ] };
    let (required, tail) = witnesses(active_log_proofs);
    for witness in required.into_iter().chain(tail) {
        match witness {
            Witness::UnexpectedSeal => lookup_let_first(
                pipeline,
                segments,
                doc! { "inc": "$log_head.incarnation", "ord": "$log_head.active_ordinal" },
                vec![
                    doc! { "$match": {
                        "agent_id": agent_id,
                        "$expr": { "$and": [
                            { "$eq": [{ "$type": "$$inc" }, "string"] },
                            head_int_type("$$ord"),
                            { "$eq": ["$incarnation", "$$inc"] },
                            { "$gte": ["$ordinal", "$$ord"] },
                        ] },
                    } },
                    doc! { "$project": { "_id": 1 } },
                    doc! { "$limit": 1_i64 },
                ],
                "log_unexpected_seal",
            ),
            Witness::PreviousSeal => lookup_let_first(
                pipeline,
                segments,
                doc! { "inc": "$log_head.incarnation", "ord": "$log_head.active_ordinal" },
                vec![
                    doc! { "$match": {
                        "agent_id": agent_id,
                        "$expr": { "$and": [
                            { "$eq": [{ "$type": "$$inc" }, "string"] },
                            head_int_type("$$ord"),
                            { "$gt": ["$$ord", 0_i64] },
                            { "$eq": ["$incarnation", "$$inc"] },
                            { "$eq": ["$ordinal", { "$subtract": ["$$ord", 1_i64] }] },
                        ] },
                    } },
                    doc! { "$limit": 1_i64 },
                ],
                "log_prev_seal",
            ),
            Witness::Creation => lookup_let_first(
                pipeline,
                log,
                doc! { "ord": "$log_head.active_ordinal", "last": "$log_head.last_seq" },
                vec![
                    doc! { "$match": {
                        "agent_id": agent_id,
                        "seq": 1_i64,
                        "$expr": { "$and": [
                            { "$eq": ["$$ord", 0_i64] },
                            { "$gt": ["$$last", 0_i64] },
                        ] },
                    } },
                    doc! { "$limit": 1_i64 },
                ],
                "log_creation",
            ),
            Witness::BelowStart => lookup_let_first(
                pipeline,
                log,
                doc! { "last": "$log_head.last_seq" },
                vec![
                    doc! { "$match": {
                        "agent_id": agent_id,
                        "seq": { "$lt": 1_i64 },
                        "$expr": head_int_type("$$last"),
                    } },
                    doc! { "$project": { "_id": 0, "found": { "$literal": true } } },
                    doc! { "$limit": 1_i64 },
                ],
                "log_outside_low",
            ),
            Witness::AboveHead => lookup_let_first(
                pipeline,
                log,
                doc! { "last": last.clone() },
                vec![
                    doc! { "$match": { "agent_id": agent_id, "$expr": { "$gt": ["$seq", "$$last"] } } },
                    doc! { "$project": { "_id": 0, "found": { "$literal": true } } },
                    doc! { "$limit": 1_i64 },
                ],
                "log_outside_high",
            ),
            Witness::ActiveTail => lookup_let_first(
                pipeline,
                log,
                doc! { "last": last.clone(), "active_count": "$log_head.active_count" },
                vec![
                    doc! { "$match": { "agent_id": agent_id, "$expr": { "$eq": ["$seq", "$$last"] } } },
                    doc! { "$limit": 1_i64 },
                    // These conditions depend only on the head, so they apply
                    // equally to every matching row, including a malformed MaxKey.
                    doc! { "$match": { "$expr": { "$and": [
                        head_int_type("$$last"), { "$gt": ["$$active_count", 0_i64] },
                    ] } } },
                ],
                "log_tail_witness",
            ),
        }
    }
}

// formal: blocked — mongodb::bson::doc! constructs the paired lookup and flatten stages.
fn lookup_let_first(
    pipeline: &mut Vec<Document>,
    from: &str,
    let_vars: Document,
    subpipeline: Vec<Document>,
    field: &str,
) {
    pipeline.push(doc! { "$lookup": {
        "from": from,
        "let": let_vars,
        "pipeline": subpipeline,
        "as": field,
    }});
    let mut set = Document::new();
    set.insert(
        field,
        doc! { "$ifNull": [{ "$arrayElemAt": [format!("${field}"), 0] }, {}] },
    );
    pipeline.push(doc! { "$set": set });
}

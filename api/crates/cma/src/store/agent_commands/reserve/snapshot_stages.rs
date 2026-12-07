//! Projection and segmented-log `$lookup` stages for batched reservation reads.
use mongodb::bson::{doc, Document};

use super::super::super::agent_log_segments;
use super::super::super::sandbox_mongo::AGENT_LOG;

/// Drop large warm-pool, terminal-receipt, and active-home subdocuments that
/// command reservation never reads, skipping redundant `NativePoolSpec`
/// JSON/SHA-256 validation while preserving non-Active lifecycle invariants.
pub(super) fn sandbox_projection_stage() -> Document {
    let remove_if_active = |path: &str| {
        doc! { "$cond": [{ "$eq": ["$status", "active"] }, "$$REMOVE", path] }
    };
    doc! { "$set": {
        "warm_pool_v2_claim_guard": "$$REMOVE",
        "op_terminal_result": "$$REMOVE",
        "op_image_update_result": "$$REMOVE",
        "op_image_update_target": "$$REMOVE",
        "op_image_update_rollback": "$$REMOVE",
        "op_image_update_target_dispatch": "$$REMOVE",
        "op_committed_phase": "$$REMOVE",
        "warm_pool_v2_detached_authority": remove_if_active("$warm_pool_v2_detached_authority"),
        "record.lifecycle.home": remove_if_active("$record.lifecycle.home"),
        "record.lifecycle.home_recovery": remove_if_active("$record.lifecycle.home_recovery"),
        "record.lifecycle.home_restore": remove_if_active("$record.lifecycle.home_restore"),
        "record.lifecycle.superseded_homes": remove_if_active("$record.lifecycle.superseded_homes"),
        "record.profile.content.software_install_commands": "$$REMOVE",
        "record.profile.content.environment_variables": "$$REMOVE",
    } }
}

pub(super) fn lookup_segmented_evidence(
    pipeline: &mut Vec<Document>,
    active_log_proofs: bool,
    agent_id: &str,
) {
    let head_int_type = |var: &str| doc! { "$in": [{ "$type": var }, ["int", "long"]] };
    lookup_let_first(
        pipeline,
        agent_log_segments::SEGMENTS,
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
    );
    lookup_let_first(
        pipeline,
        agent_log_segments::SEGMENTS,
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
    );
    lookup_let_first(
        pipeline,
        AGENT_LOG,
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
    );
    lookup_let_first(
        pipeline,
        AGENT_LOG,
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
    );
    lookup_let_first(
        pipeline,
        AGENT_LOG,
        doc! { "last": "$log_head.last_seq" },
        vec![
            doc! { "$match": {
                "agent_id": agent_id,
                "$expr": { "$and": [
                    head_int_type("$$last"),
                    { "$gt": ["$seq", "$$last"] },
                ] },
            } },
            doc! { "$project": { "_id": 0, "found": { "$literal": true } } },
            doc! { "$limit": 1_i64 },
        ],
        "log_outside_high",
    );
    if active_log_proofs {
        lookup_let_first(
            pipeline,
            AGENT_LOG,
            doc! { "last": "$log_head.last_seq", "active_count": "$log_head.active_count" },
            vec![
                doc! { "$match": {
                    "agent_id": agent_id,
                    "$expr": { "$and": [
                        head_int_type("$$last"),
                        { "$gt": ["$$active_count", 0_i64] },
                        { "$eq": ["$seq", "$$last"] },
                    ] },
                } },
                doc! { "$limit": 1_i64 },
            ],
            "log_tail_witness",
        );
    }
}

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

//! Single-round-trip snapshot discovery for sandbox retirement admission.

use std::collections::HashMap;

use cma_core_store::operation_claims::{
    folded_retirement::claim_id_bson, OPERATIONS as OPERATION_CLAIMS,
};
use cma_core_store::sandbox_storage::retirement_prefetch::{
    budget_keys_expr, decode_raw_batch, legacy_log_tail_lookup, sandbox_projection_stage,
};
use layer2_core::{OperationClaim, SandboxId, SubjectId};
use mongodb::bson::{doc, Bson, Document, RawDocumentBuf};
use mongodb::ClientSession;

use super::{corrupt, Parent};
use crate::store::agent_log_segments::{self, capture::PrefetchedSegmentedCapture};
use crate::store::sandbox_credentials::{
    issuance::COLLECTION as ISSUANCE, SANDBOX_CREDENTIALS, SANDBOX_CREDENTIAL_REVOCATIONS,
};
use crate::store::sandbox_transactions::{ApplyError, MongoSandboxStore};
use cma_core_store::retired_credentials::identity::retirement_material_projection;

pub(in crate::store) const PREFETCH_AGENT_LIMIT: usize = 64;
const PREFETCH_UNFINISHED_COMMANDS_LIMIT: usize = 128;

pub(in crate::store) struct SegmentedAgentPrefetch {
    pub heads: HashMap<String, Document>,
    pub projections: HashMap<String, Document>,
    pub corrupt_audits: HashMap<String, Vec<Document>>,
    pub segments_empty: bool,
    pub creations: HashMap<String, Document>,
    pub active_proofs: Option<HashMap<String, Document>>,
}

impl SegmentedAgentPrefetch {
    pub(in crate::store) fn take_for_agent(
        &mut self,
        agent_id: &str,
        incarnation: &str,
    ) -> PrefetchedSegmentedCapture {
        let corrupt_audit = self.corrupt_audits.remove(agent_id).and_then(|rows| {
            rows.into_iter()
                .find(|row| row.get_str("incarnation").ok() == Some(incarnation))
        });
        let active_proof = self
            .active_proofs
            .as_mut()
            .map(|proofs| proofs.remove(agent_id));
        PrefetchedSegmentedCapture {
            head: self.heads.remove(agent_id),
            projection: self.projections.remove(agent_id),
            corrupt_audit,
            segments_empty: self.segments_empty,
            creation_entry: Some(self.creations.remove(agent_id)),
            active_proof,
        }
    }
}

pub(in crate::store) struct PrefetchedCommandSettlement {
    pub unfinished_commands: Vec<Document>,
    pub command_orders: HashMap<String, Document>,
    pub model_budgets: HashMap<String, Document>,
}

pub(in crate::store) struct RetirePrefetch {
    pub operation_claim: Option<Document>,
    pub account_erasing: bool,
    pub pool_claim_guards_to_activate: Vec<String>,
    pub outbox_debts: Vec<Document>,
    pub issuance: Option<Document>,
    pub credentials: Vec<Document>,
    pub revocations: Vec<Document>,
    pub agents: Vec<Document>,
    pub legacy_log_tails: Option<HashMap<String, Vec<RawDocumentBuf>>>,
    pub command_settlement: Option<PrefetchedCommandSettlement>,
    pub segmented: Option<SegmentedAgentPrefetch>,
    pub worktrees: Vec<Document>,
    pub workspaces: Vec<Document>,
    pub bindings: Vec<Document>,
    pub sandbox_usage: Option<Option<Document>>,
}

pub(super) async fn load_for_seal(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    sandbox_id: &SandboxId,
    owner: &SubjectId,
    claim: Option<&OperationClaim>,
) -> Result<Option<(Parent, RetirePrefetch)>, ApplyError> {
    let include_segmented = store.segment_logs.observed();
    let pipeline = build_pipeline(store, sandbox_id.as_str(), owner, claim, include_segmented);
    let mut cursor = store
        .sandboxes
        .clone_with_type::<RawDocumentBuf>()
        .aggregate(pipeline)
        .batch_size(2)
        .session(&mut *tx)
        .await
        .map_err(ApplyError::Driver)?;
    if !cursor.advance(&mut *tx).await.map_err(ApplyError::Driver)? {
        return Ok(None);
    }
    let raw_batch = cursor.current().to_owned();
    if cursor.advance(&mut *tx).await.map_err(ApplyError::Driver)? {
        return Err(corrupt("multiple sandbox rows matched retirement seal"));
    }
    let (mut batch, agents, legacy_tails) =
        decode_raw_batch(&raw_batch).map_err(ApplyError::Domain)?;
    let parent = Parent::from_row(take_doc(&mut batch, "sandbox")?)?;
    let (operation_claim, account_erasing) = if claim.is_some() {
        (
            take_first_doc(&mut batch, "operation_claim")?,
            !take_docs(&mut batch, "account_deletions")?.is_empty(),
        )
    } else {
        (None, false)
    };
    let unfinished = take_docs(&mut batch, "unfinished_commands")?;
    let command_orders = take_docs(&mut batch, "command_orders")?;
    let model_budgets = take_docs(&mut batch, "model_budgets")?;
    let all_agents_loaded = agents.len() < PREFETCH_AGENT_LIMIT;
    let legacy_log_tails = all_agents_loaded.then_some(legacy_tails);
    let command_settlement =
        if all_agents_loaded && unfinished.len() < PREFETCH_UNFINISHED_COMMANDS_LIMIT {
            Some(PrefetchedCommandSettlement {
                unfinished_commands: unfinished,
                command_orders: index_by_field(command_orders, "_id")?,
                model_budgets: index_by_field(model_budgets, "_id")?,
            })
        } else {
            None
        };
    let segmented = if include_segmented && all_agents_loaded {
        let log_heads = take_docs(&mut batch, "log_heads")?;
        let log_projections = take_docs(&mut batch, "log_projections")?;
        let log_corrupt_audits = take_docs(&mut batch, "log_corrupt_audits")?;
        let log_segments_any = take_docs(&mut batch, "log_segments_any")?;
        let log_creations = take_docs(&mut batch, "log_creations")?;
        let log_active_proofs = if store.active_log_proofs {
            Some(take_docs(&mut batch, "log_active_proofs")?)
        } else {
            None
        };
        Some(SegmentedAgentPrefetch {
            heads: index_by_field(log_heads, "_id")?,
            projections: index_by_field(log_projections, "_id")?,
            corrupt_audits: group_by_field(log_corrupt_audits, "agent_id")?,
            segments_empty: log_segments_any.is_empty(),
            creations: index_by_field(log_creations, "agent_id")?,
            active_proofs: log_active_proofs
                .map(|rows| index_by_field(rows, "_id"))
                .transpose()?,
        })
    } else {
        None
    };
    let prefetch = RetirePrefetch {
        operation_claim,
        account_erasing,
        pool_claim_guards_to_activate: Vec::new(),
        outbox_debts: take_docs(&mut batch, "outbox_debts")?,
        issuance: take_first_doc(&mut batch, "issuance")?,
        credentials: take_docs(&mut batch, "credentials")?,
        revocations: take_docs(&mut batch, "revocations")?,
        agents,
        legacy_log_tails,
        command_settlement,
        segmented,
        worktrees: take_docs(&mut batch, "worktrees")?,
        workspaces: take_docs(&mut batch, "workspaces")?,
        bindings: take_docs(&mut batch, "bindings")?,
        sandbox_usage: Some(take_first_doc(&mut batch, "usage")?),
    };
    Ok(Some((parent, prefetch)))
}

fn build_pipeline(
    store: &MongoSandboxStore,
    sandbox_id: &str,
    owner: &SubjectId,
    claim: Option<&OperationClaim>,
    include_segmented: bool,
) -> Vec<Document> {
    let owner_str = owner.as_str();
    let mut pipeline = vec![
        doc! { "$match": { "_id": sandbox_id, "owner": owner_str } },
        sandbox_projection_stage(),
        doc! { "$replaceWith": { "sandbox": "$$ROOT" } },
    ];
    if let Some(claim) = claim {
        lookup(
            &mut pipeline,
            OPERATION_CLAIMS,
            vec![
                doc! { "$match": { "_id": claim_id_bson(claim) } },
                doc! { "$limit": 1_i64 },
            ],
            "operation_claim",
        );
        pipeline.push(account_deletions_lookup(owner));
    }
    lookup(
        &mut pipeline,
        "outbox_debts",
        vec![doc! { "$match": { "sandbox_id": sandbox_id, "owner_id": owner_str } }],
        "outbox_debts",
    );
    lookup(
        &mut pipeline,
        ISSUANCE,
        vec![
            doc! { "$match": { "_id": sandbox_id } },
            doc! { "$limit": 1_i64 },
        ],
        "issuance",
    );
    lookup(
        &mut pipeline,
        SANDBOX_CREDENTIALS,
        vec![
            doc! { "$match": { "sandbox_id": sandbox_id } },
            doc! { "$project": retirement_material_projection() },
        ],
        "credentials",
    );
    lookup(
        &mut pipeline,
        SANDBOX_CREDENTIAL_REVOCATIONS,
        vec![doc! { "$match": { "sandbox_id": sandbox_id } }],
        "revocations",
    );
    lookup(
        &mut pipeline,
        store.agents.name(),
        vec![
            doc! { "$match": { "sandbox_id": sandbox_id, "status": { "$ne": "deleted" } } },
            doc! { "$sort": { "_id": 1 } },
            doc! { "$limit": PREFETCH_AGENT_LIMIT as i64 },
            legacy_log_tail_lookup(store.agent_log.name()),
        ],
        "agents",
    );
    pipeline.push(doc! { "$lookup": {
        "from": store.agent_commands.name(),
        "localField": "agents._id",
        "foreignField": "agent_id",
        "pipeline": [
            { "$match": {
                "agent_id": { "$type": "string" },
                "status": { "$in": crate::store::agent_commands::records::UNFINISHED },
            } },
            { "$sort": { "agent_id": 1, "agent_order": 1 } },
            { "$limit": PREFETCH_UNFINISHED_COMMANDS_LIMIT as i64 },
        ],
        "as": "unfinished_commands",
    } });
    pipeline.push(doc! { "$lookup": {
        "from": store.agent_command_orders.name(),
        "localField": "unfinished_commands.agent_id",
        "foreignField": "_id",
        "as": "command_orders",
    } });
    pipeline.push(doc! { "$set": { "_budget_keys": budget_keys_expr() } });
    pipeline.push(doc! { "$lookup": {
        "from": store.model_budget.name(),
        "localField": "_budget_keys",
        "foreignField": "_id",
        "as": "model_budgets",
    } });
    pipeline.push(doc! { "$unset": "_budget_keys" });
    if include_segmented {
        pipeline.push(doc! { "$lookup": {
            "from": agent_log_segments::HEADS,
            "localField": "agents._id",
            "foreignField": "_id",
            "as": "log_heads",
        } });
        pipeline.push(doc! { "$lookup": {
            "from": agent_log_segments::PROJECTIONS,
            "localField": "agents._id",
            "foreignField": "_id",
            "as": "log_projections",
        } });
        pipeline.push(doc! { "$lookup": {
            "from": agent_log_segments::AUDITS,
            "localField": "agents._id",
            "foreignField": "agent_id",
            "pipeline": [
                { "$match": { "status": "corrupt" } },
                { "$project": { "_id": 1, "agent_id": 1, "incarnation": 1 } },
            ],
            "as": "log_corrupt_audits",
        } });
        pipeline.push(doc! { "$lookup": {
            "from": agent_log_segments::SEGMENTS,
            "localField": "agents._id",
            "foreignField": "agent_id",
            "pipeline": [
                { "$project": { "_id": 1 } },
                { "$limit": 1_i64 },
            ],
            "as": "log_segments_any",
        } });
        pipeline.push(doc! { "$lookup": {
            "from": store.agent_log.name(),
            "localField": "agents._id",
            "foreignField": "agent_id",
            "pipeline": [
                { "$match": { "seq": 1_i64 } },
            ],
            "as": "log_creations",
        } });
        if store.active_log_proofs {
            pipeline.push(doc! { "$lookup": {
                "from": agent_log_segments::active_proof::COLLECTION,
                "localField": "agents._id",
                "foreignField": "_id",
                "as": "log_active_proofs",
            } });
        }
    }
    lookup(
        &mut pipeline,
        store.worktrees.name(),
        vec![doc! { "$match": { "sandbox_id": sandbox_id, "status": { "$ne": "removed" } } }],
        "worktrees",
    );
    lookup(
        &mut pipeline,
        store.workspaces.name(),
        vec![doc! { "$match": { "sandbox_id": sandbox_id, "status": { "$ne": "removed" } } }],
        "workspaces",
    );
    lookup(
        &mut pipeline,
        store.bindings.records.name(),
        vec![
            doc! { "$match": {
                "record.sandbox_id": sandbox_id,
                "record.owner": owner_str,
                "record.state.status": { "$ne": "retired" },
            } },
            doc! { "$sort": { "_id": 1 } },
        ],
        "bindings",
    );
    lookup(
        &mut pipeline,
        store.sandbox_usage.name(),
        vec![
            doc! { "$match": { "_id": sandbox_id } },
            doc! { "$limit": 1_i64 },
        ],
        "usage",
    );
    pipeline
}

fn lookup(pipeline: &mut Vec<Document>, from: &str, subpipeline: Vec<Document>, field: &str) {
    pipeline.push(doc! { "$lookup": {
        "from": from,
        "pipeline": subpipeline,
        "as": field,
    }});
}

fn index_by_field(
    rows: Vec<Document>,
    field: &str,
) -> Result<HashMap<String, Document>, ApplyError> {
    let mut map = HashMap::with_capacity(rows.len());
    for row in rows {
        let key = row
            .get_str(field)
            .map_err(|_| corrupt(format!("invalid retirement prefetch key {field}")))?
            .to_owned();
        map.insert(key, row);
    }
    Ok(map)
}

fn group_by_field(
    rows: Vec<Document>,
    field: &str,
) -> Result<HashMap<String, Vec<Document>>, ApplyError> {
    let mut map: HashMap<String, Vec<Document>> = HashMap::new();
    for row in rows {
        let key = row
            .get_str(field)
            .map_err(|_| corrupt(format!("invalid retirement prefetch key {field}")))?
            .to_owned();
        map.entry(key).or_default().push(row);
    }
    Ok(map)
}

fn take_doc(batch: &mut Document, field: &str) -> Result<Document, ApplyError> {
    match batch.remove(field) {
        Some(Bson::Document(doc)) => Ok(doc),
        _ => Err(corrupt(format!("missing retirement prefetch {field}"))),
    }
}

fn take_docs(batch: &mut Document, field: &str) -> Result<Vec<Document>, ApplyError> {
    let Some(Bson::Array(items)) = batch.remove(field) else {
        return Err(corrupt(format!("missing retirement prefetch {field}")));
    };
    items
        .into_iter()
        .map(|item| match item {
            Bson::Document(doc) => Ok(doc),
            _ => Err(corrupt(format!("invalid retirement prefetch {field}"))),
        })
        .collect()
}

pub(in crate::store) fn matches_migrated_debt(
    row: &Document,
    keys: &[String; 3],
    fence: i64,
) -> bool {
    let fence_ok = match row.get("op_fence") {
        Some(Bson::Int64(value)) => *value == fence,
        Some(Bson::Int32(value)) => i64::from(*value) == fence,
        _ => false,
    };
    fence_ok
        && !row.contains_key("op_id")
        && !row.contains_key("resource_id")
        && !row.contains_key("resource_kind")
        && row
            .get_str("_id")
            .ok()
            .is_some_and(|id| keys.iter().any(|key| key == id))
}

fn take_first_doc(batch: &mut Document, field: &str) -> Result<Option<Document>, ApplyError> {
    Ok(take_docs(batch, field)?.into_iter().next())
}

/// Single-document `$lookup` on `account_deletions` matching
/// `account_deletions::subject_erasing_filter(owner)` in the same snapshot tx.
fn account_deletions_lookup(owner: &SubjectId) -> Document {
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

#[cfg(test)]
mod tests;

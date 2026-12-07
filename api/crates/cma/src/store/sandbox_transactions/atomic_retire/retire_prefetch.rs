//! Single-round-trip snapshot discovery for sandbox retirement admission.

use std::collections::HashMap;

use layer2_core::{SandboxId, SubjectId};
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;

use super::{corrupt, Parent};
use crate::store::agent_log_segments::{self, capture::PrefetchedSegmentedCapture};
use crate::store::sandbox_credentials::{
    issuance::COLLECTION as ISSUANCE, retirement_identity::retirement_material_projection,
    SANDBOX_CREDENTIALS, SANDBOX_CREDENTIAL_REVOCATIONS,
};
use crate::store::sandbox_transactions::{ApplyError, MongoSandboxStore};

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

pub(in crate::store) struct RetirePrefetch {
    pub outbox_debts: Vec<Document>,
    pub issuance: Option<Document>,
    pub credentials: Vec<Document>,
    pub revocations: Vec<Document>,
    pub agents: Vec<Document>,
    pub unfinished_commands: Option<Vec<Document>>,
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
) -> Result<Option<(Parent, RetirePrefetch)>, ApplyError> {
    let include_segmented = store.segment_logs.observed();
    let pipeline = build_pipeline(
        store,
        sandbox_id.as_str(),
        owner.as_str(),
        include_segmented,
    );
    let mut cursor = store
        .sandboxes
        .aggregate(pipeline)
        .batch_size(2)
        .session(&mut *tx)
        .await
        .map_err(ApplyError::Driver)?;
    if !cursor.advance(&mut *tx).await.map_err(ApplyError::Driver)? {
        return Ok(None);
    }
    let mut batch = cursor.deserialize_current().map_err(ApplyError::Driver)?;
    if cursor.advance(&mut *tx).await.map_err(ApplyError::Driver)? {
        return Err(corrupt("multiple sandbox rows matched retirement seal"));
    }
    let parent = Parent::from_row(take_doc(&mut batch, "sandbox")?)?;
    let agents = take_docs(&mut batch, "agents")?;
    let unfinished = take_docs(&mut batch, "unfinished_commands")?;
    let all_agents_loaded = agents.len() < PREFETCH_AGENT_LIMIT;
    let unfinished_commands = (all_agents_loaded
        && unfinished.len() < PREFETCH_UNFINISHED_COMMANDS_LIMIT)
        .then_some(unfinished);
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
        outbox_debts: take_docs(&mut batch, "outbox_debts")?,
        issuance: take_first_doc(&mut batch, "issuance")?,
        credentials: take_docs(&mut batch, "credentials")?,
        revocations: take_docs(&mut batch, "revocations")?,
        agents,
        unfinished_commands,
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
    owner: &str,
    include_segmented: bool,
) -> Vec<Document> {
    let mut pipeline = vec![
        doc! { "$match": { "_id": sandbox_id, "owner": owner } },
        doc! { "$replaceWith": { "sandbox": "$$ROOT" } },
    ];
    lookup(
        &mut pipeline,
        "outbox_debts",
        vec![doc! { "$match": { "sandbox_id": sandbox_id, "owner_id": owner } }],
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
                "record.owner": owner,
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

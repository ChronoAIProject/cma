//! Single-round-trip snapshot read for direct personal-owner command admission.
//! Fetches lineage, policy absence, active-share absence, account-deletion
//! standing, outer idempotency claim, command ledger, and queue state together.

use cma_core_store::direct_command_snapshot::rules::{
    row_plan, snapshot_admission, waiting, Admission, SnapshotFacts,
};
use layer2_core::sandbox::agent_io::{AgentCommand, DirectPersonalCommandRequest};
use mongodb::bson::{doc, Bson, Document, RawDocumentBuf};
use mongodb::ClientSession;

use super::super::super::agent_log_segments::{
    self, ordinary::PrefetchedSource as PrefetchedLogSource,
};
use super::super::super::sandbox_mongo::MongoSandboxStore;
use super::super::records;
use super::snapshot::waiting_filter;
use super::snapshot_stages::{lookup_segmented_evidence, sandbox_projection_stage};

const DIRECT_FIELDS: [&str; 13] = [
    "agent",
    "worktree",
    "workspace",
    "sandbox",
    "policy",
    "any_share",
    "account_deletion",
    "operation_claim",
    "existing",
    "command_id_exists",
    "waiting",
    "order",
    "budget_settings",
];
const SEGMENTED_FIELDS: [&str; 10] = [
    "log_head",
    "log_projection",
    "log_corrupt_audit",
    "log_active_proof",
    "log_unexpected_seal",
    "log_prev_seal",
    "log_creation",
    "log_outside_low",
    "log_outside_high",
    "log_tail_witness",
];

pub(super) enum DirectSnapshot {
    AccountDeletionInProgress,
    Fallback,
    Loaded(Box<LoadedDirectSnapshot>),
}

pub(super) struct LoadedDirectSnapshot {
    pub(super) agent_row: Document,
    pub(super) worktree_row: Document,
    pub(super) workspace_row: Document,
    pub(super) parent_row: Document,
    pub(super) order_row: Option<Document>,
    pub(super) log_source: Option<PrefetchedLogSource>,
    pub(super) budget_settings_row: Option<Document>,
    pub(super) command_id_exists: bool,
    pub(super) waiting: u64,
}

// formal: core — Read the snapshot and apply exact row, standing and queue proofs before admission. | direct_command_snapshot::rules::row_plan | direct_command_snapshot::rules::snapshot_admission | direct_command_snapshot::rules::waiting
pub(super) async fn load(
    store: &MongoSandboxStore,
    request: &DirectPersonalCommandRequest,
    scope: &str,
    session: &mut ClientSession,
) -> Result<DirectSnapshot, mongodb::error::Error> {
    let include_segmented = store.segment_logs.observed();
    let base_len = DIRECT_FIELDS.len();
    let plan = row_plan(include_segmented);
    let expected_len = plan.rows;
    let tail_witness_index = plan.tail;
    let pipeline = build_pipeline(store, request, scope, include_segmented);
    let mut cursor = store
        .agents
        .aggregate(pipeline)
        .batch_size(plan.batch)
        .session(&mut *session)
        .await?;
    let mut documents = Vec::with_capacity(expected_len);
    let mut tail_witness: Option<RawDocumentBuf> = None;
    let mut seen = 0_usize;
    while cursor.advance(&mut *session).await? {
        if tail_witness_index == Some(seen) {
            let raw = cursor.current();
            if !raw.is_empty() {
                tail_witness = Some(raw.to_owned());
            }
        } else {
            documents.push(cursor.deserialize_current()?);
        }
        seen += 1;
        if seen > expected_len {
            return Ok(DirectSnapshot::Fallback);
        }
    }
    if seen != expected_len {
        return Ok(DirectSnapshot::Fallback);
    }
    let segmented_docs = if include_segmented {
        Some(documents.split_off(base_len))
    } else {
        None
    };
    let Ok(
        [agent_row, worktree_row, workspace_row, parent_row, policy_row, any_share_row, account_deletion_row, op_claim_row, existing_row, cmd_exists_row, waiting_doc, order_row, budget_settings_row],
    ): Result<[Document; 13], _> = documents.try_into()
    else {
        return Ok(DirectSnapshot::Fallback);
    };
    // Preserve strict standing-first refusal precedence before inspecting
    // idempotency replays, shares, or missing lineage rows.
    match snapshot_admission(SnapshotFacts {
        account_deletion: !account_deletion_row.is_empty(),
        outer_claim: !op_claim_row.is_empty(),
        existing_command: !existing_row.is_empty(),
        explicit_policy: !policy_row.is_empty(),
        active_share: !any_share_row.is_empty(),
        agent: !agent_row.is_empty(),
        worktree: !worktree_row.is_empty(),
        workspace: !workspace_row.is_empty(),
        sandbox: !parent_row.is_empty(),
    }) {
        Admission::AccountDeletion => return Ok(DirectSnapshot::AccountDeletionInProgress),
        Admission::Fallback => return Ok(DirectSnapshot::Fallback),
        Admission::Eligible => {}
    }
    let Some(waiting) = waiting(
        waiting_doc.is_empty(),
        waiting_doc.get("n").and_then(records::integer),
    ) else {
        return Ok(DirectSnapshot::Fallback);
    };
    let log_source = match segmented_docs {
        Some(docs) => {
            let Ok(
                [log_head, log_projection, log_corrupt_audit, log_active_proof, log_unexpected_seal, log_prev_seal, log_creation, log_outside_low, log_outside_high],
            ): Result<[Document; 9], _> = docs.try_into()
            else {
                return Ok(DirectSnapshot::Fallback);
            };
            let head_usable = !log_head.is_empty()
                && log_head.get_str("incarnation").is_ok()
                && log_head
                    .get("active_ordinal")
                    .and_then(records::integer)
                    .is_some()
                && log_head
                    .get("last_seq")
                    .and_then(records::integer)
                    .is_some();
            let active_proof = store
                .active_log_proofs
                .then(|| (!log_active_proof.is_empty()).then_some(log_active_proof));
            let prefetched_tail_witness =
                (store.active_log_proofs && head_usable).then_some(tail_witness);
            Some(PrefetchedLogSource {
                head: (!log_head.is_empty()).then_some(log_head),
                projection: (!log_projection.is_empty()).then_some(log_projection),
                corrupt_audit: (!log_corrupt_audit.is_empty()).then_some(log_corrupt_audit),
                active_proof,
                unexpected_seal: head_usable
                    .then(|| (!log_unexpected_seal.is_empty()).then_some(log_unexpected_seal)),
                prev_seal: head_usable
                    .then(|| (!log_prev_seal.is_empty()).then_some(log_prev_seal)),
                creation: head_usable.then(|| (!log_creation.is_empty()).then_some(log_creation)),
                outside: head_usable
                    .then(|| !log_outside_low.is_empty() || !log_outside_high.is_empty()),
                tail_witness: prefetched_tail_witness,
            })
        }
        None => None,
    };
    Ok(DirectSnapshot::Loaded(Box::new(LoadedDirectSnapshot {
        agent_row,
        worktree_row,
        workspace_row,
        parent_row,
        order_row: (!order_row.is_empty()).then_some(order_row),
        log_source,
        budget_settings_row: (!budget_settings_row.is_empty()).then_some(budget_settings_row),
        command_id_exists: !cmd_exists_row.is_empty(),
        waiting,
    })))
}

fn build_pipeline(
    store: &MongoSandboxStore,
    request: &DirectPersonalCommandRequest,
    scope: &str,
    include_segmented: bool,
) -> Vec<Document> {
    let agent_id = request.agent_id.as_str();
    let owner_str = request.caller.subject.as_str();
    let mut pipeline = vec![
        doc! { "$match": { "_id": agent_id, "owner": owner_str } },
        doc! { "$replaceWith": { "agent": "$$ROOT" } },
    ];
    join_first(
        &mut pipeline,
        store.worktrees.name(),
        "agent.record.worktree_id",
        "_id",
        vec![doc! { "$limit": 1_i64 }],
        "worktree",
    );
    join_first(
        &mut pipeline,
        store.workspaces.name(),
        "worktree.record.workspace_id",
        "_id",
        vec![doc! { "$limit": 1_i64 }],
        "workspace",
    );
    join_first(
        &mut pipeline,
        store.sandboxes.name(),
        "workspace.record.sandbox_id",
        "_id",
        vec![doc! { "$limit": 1_i64 }, sandbox_projection_stage()],
        "sandbox",
    );
    join_first(
        &mut pipeline,
        store.resource_policies.name(),
        "sandbox._id",
        "_id",
        vec![doc! { "$limit": 1_i64 }],
        "policy",
    );
    join_first(
        &mut pipeline,
        store.resource_shares.name(),
        "sandbox._id",
        "sandbox_id",
        vec![
            doc! { "$match": { "sandbox_id": { "$ne": Bson::Null }, "revoked": false } },
            doc! { "$project": { "_id": 1 } },
            doc! { "$limit": 1_i64 },
        ],
        "any_share",
    );
    lookup_first(
        &mut pipeline,
        crate::store::account_deletions::RECORDS,
        vec![
            doc! { "$match": {
                "subject_hash": layer2_core::account_deletion::subject_hash(&request.caller.subject),
                "$or": [
                    { "active_subject_hash": { "$exists": true } },
                    { "status": { "$ne": "completed" } },
                    { "status": { "$type": "array" } },
                ],
            } },
            doc! { "$project": { "_id": 1 } },
            doc! { "$limit": 1_i64 },
        ],
        "account_deletion",
    );
    lookup_first(
        &mut pipeline,
        crate::store::operation::OPERATIONS,
        vec![
            doc! { "$match": { "_id": super::super::retry::claim_id_bson(&request.claim) } },
            doc! { "$project": { "_id": 1 } },
            doc! { "$limit": 1_i64 },
        ],
        "operation_claim",
    );
    lookup_first(
        &mut pipeline,
        store.agent_commands.name(),
        vec![
            doc! { "$match": { "scope": scope, "key_sha256": &request.key_sha256 } },
            doc! { "$project": { "_id": 1 } },
            doc! { "$limit": 1_i64 },
        ],
        "existing",
    );
    lookup_first(
        &mut pipeline,
        store.agent_commands.name(),
        vec![
            doc! { "$match": { "_id": request.command_id.as_str() } },
            doc! { "$project": { "_id": 1 } },
            doc! { "$limit": 1_i64 },
        ],
        "command_id_exists",
    );
    lookup_first(
        &mut pipeline,
        store.agent_commands.name(),
        vec![
            doc! { "$match": waiting_filter(agent_id) },
            doc! { "$limit": i64::from(request.queue_capacity.max(1)) },
            doc! { "$count": "n" },
        ],
        "waiting",
    );
    lookup_first(
        &mut pipeline,
        store.agent_command_orders.name(),
        vec![
            doc! { "$match": { "_id": agent_id } },
            doc! { "$limit": 1_i64 },
        ],
        "order",
    );
    if matches!(request.command, AgentCommand::Message { .. }) {
        lookup_first(
            &mut pipeline,
            store.budget_settings.name(),
            vec![
                doc! { "$match": { "_id": "platform" } },
                doc! { "$limit": 1_i64 },
            ],
            "budget_settings",
        );
    }
    if include_segmented {
        lookup_first(
            &mut pipeline,
            agent_log_segments::HEADS,
            vec![
                doc! { "$match": { "_id": agent_id } },
                doc! { "$limit": 1_i64 },
            ],
            "log_head",
        );
        lookup_first(
            &mut pipeline,
            agent_log_segments::PROJECTIONS,
            vec![
                doc! { "$match": { "_id": agent_id } },
                doc! { "$limit": 1_i64 },
            ],
            "log_projection",
        );
        lookup_first(
            &mut pipeline,
            agent_log_segments::AUDITS,
            vec![
                doc! { "$match": { "agent_id": agent_id, "status": "corrupt" } },
                doc! { "$project": { "_id": 1, "incarnation": 1 } },
                doc! { "$limit": 1_i64 },
            ],
            "log_corrupt_audit",
        );
        if store.active_log_proofs {
            lookup_first(
                &mut pipeline,
                agent_log_segments::active_proof::COLLECTION,
                vec![
                    doc! { "$match": { "_id": agent_id } },
                    doc! { "$limit": 1_i64 },
                ],
                "log_active_proof",
            );
        }
        lookup_segmented_evidence(&mut pipeline, store.active_log_proofs, agent_id);
    }
    let fields = DIRECT_FIELDS.iter().chain(if include_segmented {
        SEGMENTED_FIELDS.iter()
    } else {
        [].iter()
    });
    let records: Vec<Document> = fields
        .map(|field| doc! { "$ifNull": [format!("${field}"), {}] })
        .collect();
    pipeline.extend([
        doc! { "$project": { "_id": 0, "records": records } },
        doc! { "$unwind": "$records" },
        doc! { "$replaceWith": "$records" },
    ]);
    pipeline
}

fn join_first(
    pipeline: &mut Vec<Document>,
    from: &str,
    local: &str,
    foreign: &str,
    subpipeline: Vec<Document>,
    field: &str,
) {
    pipeline.push(doc! { "$lookup": {
        "from": from,
        "localField": local,
        "foreignField": foreign,
        "pipeline": subpipeline,
        "as": field,
    } });
    flatten_first(pipeline, field);
}

fn lookup_first(pipeline: &mut Vec<Document>, from: &str, subpipeline: Vec<Document>, field: &str) {
    pipeline.push(doc! { "$lookup": {
        "from": from,
        "pipeline": subpipeline,
        "as": field,
    } });
    flatten_first(pipeline, field);
}

fn flatten_first(pipeline: &mut Vec<Document>, field: &str) {
    let mut set = Document::new();
    set.insert(
        field,
        doc! { "$ifNull": [{ "$arrayElemAt": [format!("${field}"), 0] }, {}] },
    );
    pipeline.push(doc! { "$set": set });
}

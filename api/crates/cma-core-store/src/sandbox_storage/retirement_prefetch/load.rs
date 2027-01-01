//! Single-round-trip snapshot discovery for sandbox retirement admission.

use std::collections::HashMap;

use super::rules::{
    claim_evidence, first_row, migrated_debt_held, prefetch_scope, prefetched_audit_position,
    requested_lookups, single_prefetch_row, usable_part, BatchPart, MigratedDebt,
    PREFETCH_UNFINISHED_COMMANDS_LIMIT,
};
use super::{budget_keys_expr, decode_raw_batch, legacy_log_tail_lookup, sandbox_projection_stage};
use crate::agent_commands::records::UNFINISHED;
pub use crate::agent_log_segments::capture::PrefetchedSegmentedCapture;
use crate::agent_log_segments::{AUDITS, HEADS, PROJECTIONS, SEGMENTS};
use crate::agent_log_storage::ACTIVE_PROOFS;
use crate::core_store::WORKSPACES;
use crate::operation_claims::{folded_retirement::claim_id_bson, OPERATIONS as OPERATION_CLAIMS};
use crate::sandbox_transactions::ApplyError;
use crate::{CoreStore, AGENTS, AGENT_COMMANDS, AGENT_COMMAND_ORDERS};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::{OperationClaim, SandboxId, SubjectId};
use mongodb::bson::{doc, Bson, Document, RawDocumentBuf};
use mongodb::ClientSession;

const AGENT_LOG: &str = "agent_log";
const WORKTREES: &str = "worktrees";

pub use super::rules::PREFETCH_AGENT_LIMIT;

/// Collections and the credential projection that other storage parts own.
pub struct RetirementPrefetchNames {
    pub issuance: &'static str,
    pub credentials: &'static str,
    pub credential_projection: Document,
    pub revocations: &'static str,
    pub account_deletions: &'static str,
    pub model_budgets: &'static str,
    pub bindings: &'static str,
    pub usage: &'static str,
}

/// One Sandbox whose retirement evidence is read in a single command.
#[derive(Clone, Copy)]
pub struct RetirementPrefetchRequest<'a> {
    pub sandbox_id: &'a SandboxId,
    pub owner: &'a SubjectId,
    pub claim: Option<&'a OperationClaim>,
    /// Whether this process has seen segmented logs.
    pub segmented: bool,
    pub active_proofs: bool,
}

pub struct SegmentedAgentPrefetch {
    pub heads: HashMap<String, Document>,
    pub projections: HashMap<String, Document>,
    pub corrupt_audits: HashMap<String, Vec<Document>>,
    pub segments_empty: bool,
    pub creations: HashMap<String, Document>,
    pub active_proofs: Option<HashMap<String, Document>>,
}

impl SegmentedAgentPrefetch {
    // formal: core — Move the rows of one Agent out of the maps, with the first audit of its own incarnation. | sandbox_storage::retirement_prefetch::rules::prefetched_audit_position
    pub fn take_for_agent(
        &mut self,
        agent_id: &str,
        incarnation: &str,
    ) -> PrefetchedSegmentedCapture {
        let corrupt_audit = self.corrupt_audits.remove(agent_id).and_then(|mut rows| {
            let stored = rows.iter().map(|row| row.get_str("incarnation").ok());
            let stored: Vec<_> = stored.collect();
            let first = prefetched_audit_position(&stored, incarnation)?;
            Some(rows.swap_remove(first))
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

pub struct PrefetchedCommandSettlement {
    pub unfinished_commands: Vec<Document>,
    pub command_orders: HashMap<String, Document>,
    pub model_budgets: HashMap<String, Document>,
}

pub struct RetirePrefetch {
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

impl CoreStore {
    /// Read the Sandbox and every row that its retirement checks in one command.
    // formal: blocked — Refuse a second Sandbox row, decode the parent before the other evidence and keep only complete lists. | MongoDB driver and BSON aggregation batch | The second row is asked for only after a first one, and single_prefetch_row judges both. Decided by sandbox_storage::retirement_prefetch::rules::single_prefetch_row, sandbox_storage::retirement_prefetch::rules::requested_lookups, sandbox_storage::retirement_prefetch::rules::claim_evidence and sandbox_storage::retirement_prefetch::rules::prefetch_scope. | unanswered_reads::an_unread_parent_is_not_retired
    pub async fn load_retirement_prefetch<P>(
        &self,
        names: &RetirementPrefetchNames,
        request: RetirementPrefetchRequest<'_>,
        decode_parent: impl FnOnce(Document) -> Result<P, ApplyError>,
        tx: &mut ClientSession,
    ) -> Result<Option<(P, RetirePrefetch)>, ApplyError> {
        let pipeline = retirement_prefetch_pipeline(names, request);
        let mut cursor = self
            .sandboxes()
            .clone_with_type::<RawDocumentBuf>()
            .aggregate(pipeline)
            .batch_size(2)
            .session(&mut *tx)
            .await
            .map_err(ApplyError::Driver)?;
        let first = if cursor.advance(&mut *tx).await.map_err(ApplyError::Driver)? {
            Some(cursor.current().to_owned())
        } else {
            None
        };
        let second =
            first.is_some() && cursor.advance(&mut *tx).await.map_err(ApplyError::Driver)?;
        let Some(raw_batch) = single_prefetch_row(first, second)
            .map_err(|_| corrupt("multiple sandbox rows matched retirement seal"))?
        else {
            return Ok(None);
        };
        let (mut batch, agents, legacy_tails) =
            decode_raw_batch(&raw_batch).map_err(ApplyError::Domain)?;
        let parent = decode_parent(take_doc(&mut batch, "sandbox")?)?;
        let requested = requested_lookups(request.claim, request.segmented, request.active_proofs);
        let claimed = claim_evidence(match requested.claim_and_account {
            Some(_) => Some((
                take_first_doc(&mut batch, "operation_claim")?,
                take_docs(&mut batch, "account_deletions")?,
            )),
            None => None,
        });
        let unfinished = take_docs(&mut batch, "unfinished_commands")?;
        let command_orders = take_docs(&mut batch, "command_orders")?;
        let model_budgets = take_docs(&mut batch, "model_budgets")?;
        let scope = prefetch_scope(
            agents.len(),
            unfinished.len(),
            requested.segmented,
            requested.active_proofs,
        );
        let legacy_log_tails = scope.log_tails.then_some(legacy_tails);
        let command_settlement = if scope.commands {
            Some(PrefetchedCommandSettlement {
                unfinished_commands: unfinished,
                command_orders: index_by_field(command_orders, "_id")?,
                model_budgets: index_by_field(model_budgets, "_id")?,
            })
        } else {
            None
        };
        let segmented = if scope.segmented {
            let log_heads = take_docs(&mut batch, "log_heads")?;
            let log_projections = take_docs(&mut batch, "log_projections")?;
            let log_corrupt_audits = take_docs(&mut batch, "log_corrupt_audits")?;
            let log_segments_any = take_docs(&mut batch, "log_segments_any")?;
            let log_creations = take_docs(&mut batch, "log_creations")?;
            let log_active_proofs = if scope.active_proofs {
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
            operation_claim: claimed.operation_claim,
            account_erasing: claimed.account_erasing,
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
}

/// The exact stages of the prefetch command.
// formal: blocked — Add the claim, segment and active proof lookups only when they are requested. | BSON document builder | Decided by sandbox_storage::retirement_prefetch::rules::requested_lookups. | retirement_prefetch::optional_lookups_follow_the_request
pub fn retirement_prefetch_pipeline(
    names: &RetirementPrefetchNames,
    request: RetirementPrefetchRequest<'_>,
) -> Vec<Document> {
    let sandbox_id = request.sandbox_id.as_str();
    let owner_str = request.owner.as_str();
    let requested = requested_lookups(request.claim, request.segmented, request.active_proofs);
    let mut pipeline = vec![
        doc! { "$match": { "_id": sandbox_id, "owner": owner_str } },
        sandbox_projection_stage(),
        doc! { "$replaceWith": { "sandbox": "$$ROOT" } },
    ];
    if let Some(claim) = requested.claim_and_account {
        lookup(
            &mut pipeline,
            OPERATION_CLAIMS,
            vec![
                doc! { "$match": { "_id": claim_id_bson(claim) } },
                doc! { "$limit": 1_i64 },
            ],
            "operation_claim",
        );
        pipeline.push(account_deletions_lookup(
            names.account_deletions,
            request.owner,
        ));
    }
    lookup(
        &mut pipeline,
        "outbox_debts",
        vec![doc! { "$match": { "sandbox_id": sandbox_id, "owner_id": owner_str } }],
        "outbox_debts",
    );
    lookup(
        &mut pipeline,
        names.issuance,
        vec![
            doc! { "$match": { "_id": sandbox_id } },
            doc! { "$limit": 1_i64 },
        ],
        "issuance",
    );
    lookup(
        &mut pipeline,
        names.credentials,
        vec![
            doc! { "$match": { "sandbox_id": sandbox_id } },
            doc! { "$project": names.credential_projection.clone() },
        ],
        "credentials",
    );
    lookup(
        &mut pipeline,
        names.revocations,
        vec![doc! { "$match": { "sandbox_id": sandbox_id } }],
        "revocations",
    );
    lookup(
        &mut pipeline,
        AGENTS,
        vec![
            doc! { "$match": { "sandbox_id": sandbox_id, "status": { "$ne": "deleted" } } },
            doc! { "$sort": { "_id": 1 } },
            doc! { "$limit": PREFETCH_AGENT_LIMIT as i64 },
            legacy_log_tail_lookup(AGENT_LOG),
        ],
        "agents",
    );
    pipeline.push(doc! { "$lookup": {
        "from": AGENT_COMMANDS,
        "localField": "agents._id",
        "foreignField": "agent_id",
        "pipeline": [
            { "$match": {
                "agent_id": { "$type": "string" },
                "status": { "$in": UNFINISHED },
            } },
            { "$sort": { "agent_id": 1, "agent_order": 1 } },
            { "$limit": PREFETCH_UNFINISHED_COMMANDS_LIMIT as i64 },
        ],
        "as": "unfinished_commands",
    } });
    pipeline.push(doc! { "$lookup": {
        "from": AGENT_COMMAND_ORDERS,
        "localField": "unfinished_commands.agent_id",
        "foreignField": "_id",
        "as": "command_orders",
    } });
    pipeline.push(doc! { "$set": { "_budget_keys": budget_keys_expr() } });
    pipeline.push(doc! { "$lookup": {
        "from": names.model_budgets,
        "localField": "_budget_keys",
        "foreignField": "_id",
        "as": "model_budgets",
    } });
    pipeline.push(doc! { "$unset": "_budget_keys" });
    if requested.segmented {
        pipeline.push(doc! { "$lookup": {
            "from": HEADS,
            "localField": "agents._id",
            "foreignField": "_id",
            "as": "log_heads",
        } });
        pipeline.push(doc! { "$lookup": {
            "from": PROJECTIONS,
            "localField": "agents._id",
            "foreignField": "_id",
            "as": "log_projections",
        } });
        pipeline.push(doc! { "$lookup": {
            "from": AUDITS,
            "localField": "agents._id",
            "foreignField": "agent_id",
            "pipeline": [
                { "$match": { "status": "corrupt" } },
                { "$project": { "_id": 1, "agent_id": 1, "incarnation": 1 } },
            ],
            "as": "log_corrupt_audits",
        } });
        pipeline.push(doc! { "$lookup": {
            "from": SEGMENTS,
            "localField": "agents._id",
            "foreignField": "agent_id",
            "pipeline": [
                { "$project": { "_id": 1 } },
                { "$limit": 1_i64 },
            ],
            "as": "log_segments_any",
        } });
        pipeline.push(doc! { "$lookup": {
            "from": AGENT_LOG,
            "localField": "agents._id",
            "foreignField": "agent_id",
            "pipeline": [
                { "$match": { "seq": 1_i64 } },
            ],
            "as": "log_creations",
        } });
        if requested.active_proofs {
            pipeline.push(doc! { "$lookup": {
                "from": ACTIVE_PROOFS,
                "localField": "agents._id",
                "foreignField": "_id",
                "as": "log_active_proofs",
            } });
        }
    }
    lookup(
        &mut pipeline,
        WORKTREES,
        vec![doc! { "$match": { "sandbox_id": sandbox_id, "status": { "$ne": "removed" } } }],
        "worktrees",
    );
    lookup(
        &mut pipeline,
        WORKSPACES,
        vec![doc! { "$match": { "sandbox_id": sandbox_id, "status": { "$ne": "removed" } } }],
        "workspaces",
    );
    lookup(
        &mut pipeline,
        names.bindings,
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
        names.usage,
        vec![
            doc! { "$match": { "_id": sandbox_id } },
            doc! { "$limit": 1_i64 },
        ],
        "usage",
    );
    pipeline
}

// formal: no decision — Append one lookup stage.
fn lookup(pipeline: &mut Vec<Document>, from: &str, subpipeline: Vec<Document>, field: &str) {
    pipeline.push(doc! { "$lookup": {
        "from": from,
        "pipeline": subpipeline,
        "as": field,
    }});
}

#[doc(hidden)]
// formal: blocked — Key each row by a stored string field. The driver refuses a row without it. A later row replaces an earlier one with the same key. | BSON and HashMap | No choice here. Every lookup reads a key that is unique in its collection. | retirement_prefetch::rows_are_keyed_by_their_stored_name
pub fn index_by_field(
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

#[doc(hidden)]
// formal: blocked — Group the rows by a stored string field in their order. The driver refuses a row without it. | BSON and HashMap | No choice here. Every row is kept. | retirement_prefetch::rows_are_keyed_by_their_stored_name
pub fn group_by_field(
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

#[doc(hidden)]
// formal: blocked — Name whether one part of the batch is a document. | BSON | Decided by sandbox_storage::retirement_prefetch::rules::usable_part. | retirement_prefetch::each_part_of_the_batch_keeps_its_type
pub fn document_part(part: Option<Bson>) -> BatchPart<Document> {
    match part {
        None => BatchPart::Missing,
        Some(Bson::Document(document)) => BatchPart::Expected(document),
        Some(_) => BatchPart::Other,
    }
}

#[doc(hidden)]
// formal: blocked — Name whether one part of the batch is a list. | BSON | Decided by sandbox_storage::retirement_prefetch::rules::usable_part. | retirement_prefetch::each_part_of_the_batch_keeps_its_type
pub fn list_part(part: Option<Bson>) -> BatchPart<Vec<Bson>> {
    match part {
        None => BatchPart::Missing,
        Some(Bson::Array(items)) => BatchPart::Expected(items),
        Some(_) => BatchPart::Other,
    }
}

#[doc(hidden)]
// formal: core — Take one document out of the batch. A missing part or another type is corrupt. | sandbox_storage::retirement_prefetch::rules::usable_part
pub fn take_doc(batch: &mut Document, field: &str) -> Result<Document, ApplyError> {
    usable_part(document_part(batch.remove(field)))
        .ok_or_else(|| corrupt(format!("missing retirement prefetch {field}")))
}

#[doc(hidden)]
// formal: core — Take one list of documents out of the batch. A missing list, or anything else in it, is corrupt. | sandbox_storage::retirement_prefetch::rules::usable_part
pub fn take_docs(batch: &mut Document, field: &str) -> Result<Vec<Document>, ApplyError> {
    usable_part(list_part(batch.remove(field)))
        .ok_or_else(|| corrupt(format!("missing retirement prefetch {field}")))?
        .into_iter()
        .map(|item| {
            usable_part(document_part(Some(item)))
                .ok_or_else(|| corrupt(format!("invalid retirement prefetch {field}")))
        })
        .collect()
}

/// Whether one of the stored debts is the unscoped predecessor of this retirement.
// formal: core — Compare the stored ID and fence of every debt that names no operation and no resource. | sandbox_storage::retirement_prefetch::rules::migrated_debt_held
pub fn holds_migrated_debt(rows: &[Document], keys: &[String; 3], fence: i64) -> bool {
    let debts = rows.iter().map(|row| MigratedDebt {
        id: row.get_str("_id").ok(),
        fence: match row.get("op_fence") {
            Some(Bson::Int64(value)) => Some(*value),
            Some(Bson::Int32(value)) => Some(i64::from(*value)),
            _ => None,
        },
        names_operation: row.contains_key("op_id"),
        names_resource_id: row.contains_key("resource_id"),
        names_resource_kind: row.contains_key("resource_kind"),
    });
    let debts: Vec<_> = debts.collect();
    migrated_debt_held(&debts, [&keys[0], &keys[1], &keys[2]], fence)
}

#[doc(hidden)]
// formal: core — Take the first row of a list that the pipeline limits to one row. | sandbox_storage::retirement_prefetch::rules::first_row
pub fn take_first_doc(batch: &mut Document, field: &str) -> Result<Option<Document>, ApplyError> {
    Ok(first_row(take_docs(batch, field)?))
}

/// Single-document `$lookup` on `account_deletions` matching
/// `account_deletions::subject_erasing_filter(owner)` in the same snapshot tx.
#[doc(hidden)]
// formal: blocked — Ask for one open deletion of the account in the same snapshot. | BSON | No choice here. The filter holds the comparison. | retirement_prefetch::an_open_deletion_of_the_account_is_looked_up
pub fn account_deletions_lookup(from: &str, owner: &SubjectId) -> Document {
    doc! { "$lookup": {
        "from": from,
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

// formal: no decision — Keep the original error text in a corrupt-record error.
fn corrupt(error: impl std::fmt::Display) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
}

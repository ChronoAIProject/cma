use super::*;
use crate::store::agent_log_segments::transaction_scope::RetirementScope;
use crate::store::outbox_debts::{
    verify_stored_identity, Origin, PoolClaimCleanupPayload, POOL_CLAIM_ADOPTED_EVIDENCE,
};
use crate::store::sandbox_transactions::atomic_retire::RetirePrefetch;
use crate::store::sandbox_transactions::ApplyError;
use cma_am_mongo_primitives::guarded::{preempt_with_fence, GuardedWriteError, PreemptionOutcome};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::WorkspaceStatus;
use layer2_core::WorkspaceId;
use layer2_core::{DeterministicKeyTree, OutboxStatus};
use mongodb::bson::Bson;
use mongodb::Collection;

mod attempts;
mod historical;
pub(super) use attempts::{RetirementAttemptError, RetirementTransactionStart};
pub(super) use historical::HistoricalObligations;

pub(super) fn positive_integer(row: &Document, field: &str) -> Result<u64, ApplyError> {
    let value = match row.get(field) {
        Some(Bson::Int32(value)) => i64::from(*value),
        Some(Bson::Int64(value)) => *value,
        _ => return Err(child_error(format!("invalid integer field {field}"))),
    };
    u64::try_from(value)
        .ok()
        .filter(|value| *value != 0)
        .ok_or_else(|| child_error(format!("invalid positive integer field {field}")))
}

pub(super) async fn inherited_reference(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    row: &Document,
    retire: &Origin,
    kind: layer2_core::CompensationDebtKind,
) -> Result<crate::store::outbox_debts::DebtRef, ApplyError> {
    use crate::store::outbox_debts::DebtRef;
    use layer2_core::DeterministicKeyTree;

    let invalid = || child_error("retirement predecessor debt has inconsistent identity");
    let key = row.get_str("_id").map_err(child_error)?;
    let fence = positive_integer(row, "op_fence")?;
    if row.get_str("owner_id").ok() != Some(retire.owner_id.as_str())
        || row.get_str("sandbox_id").ok() != Some(retire.sandbox_id.as_str())
        || row.get_str("debt_key").ok() != Some(key)
    {
        return Err(invalid());
    }
    let expected = match (
        row.get("resource_kind"),
        row.get("resource_id"),
        row.get("op_id"),
    ) {
        // Historical rows have no operation ID. Debt keys use the resource,
        // kind, and fence for both historical and native rows.
        (None, None, None) => DeterministicKeyTree::new(retire.sandbox_id.as_str(), "", fence)
            .compensation_debt_key(kind),
        (Some(Bson::String(resource)), Some(Bson::String(id)), Some(Bson::String(op_id))) => {
            if [id, op_id]
                .into_iter()
                .any(|value| value.trim().is_empty() || value.chars().any(char::is_control))
            {
                return Err(invalid());
            }
            match resource.as_str() {
                "sandbox" if id == retire.sandbox_id.as_str() && fence < retire.op_fence => {}
                "workspace" | "agent" => {
                    if kind != layer2_core::CompensationDebtKind::ChannelUnbind {
                        return Err(invalid());
                    }
                    let collection = if resource == "workspace" {
                        &store.workspaces
                    } else {
                        &store.agents
                    };
                    let child = collection
                        .find_one(doc! { "_id": id })
                        .session(&mut *tx)
                        .await
                        .map_err(ApplyError::Driver)?
                        .ok_or_else(invalid)?;
                    if child.get_str("owner").ok() != Some(retire.owner_id.as_str())
                        || child.get_str("sandbox_id").ok() != Some(retire.sandbox_id.as_str())
                    {
                        return Err(invalid());
                    }
                }
                _ => return Err(invalid()),
            }
            DeterministicKeyTree::new(id.as_str(), op_id.as_str(), fence)
                .compensation_debt_key(kind)
        }
        _ => return Err(invalid()),
    };
    if key != expected {
        return Err(invalid());
    }
    Ok(DebtRef {
        key: key.into(),
        kind,
        origin_fence: fence,
    })
}

pub(super) fn child_error(error: impl std::fmt::Display) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
}

pub(super) enum PriorPoolClaim {
    GuardPending(String),
    Pending,
    Settled,
    Adopted(Box<AdoptedPoolClaim>),
}

pub(super) struct AdoptedPoolClaim {
    pub(super) op_id: String,
    pub(super) fence: u64,
    pub(super) payload: PoolClaimCleanupPayload,
}

pub(super) async fn prior_pool_claim(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    row: &Document,
    retire: &Origin,
    fence: u64,
) -> Result<PriorPoolClaim, ApplyError> {
    let invalid = || child_error("retirement predecessor pool claim cleanup is inconsistent");
    verify_stored_identity(row).map_err(child_error)?;
    let op_id = row.get_str("op_id").map_err(child_error)?;
    let payload: PoolClaimCleanupPayload = mongodb::bson::deserialize_from_document(
        row.get_document("payload").map_err(child_error)?.clone(),
    )
    .map_err(child_error)?;
    let claim_key =
        DeterministicKeyTree::new(retire.sandbox_id.as_str(), op_id, fence).pool_claim_lease_key();
    if row.get_str("resource_kind").ok() != Some("sandbox")
        || payload.sandbox_id != retire.sandbox_id.as_str()
        || payload.claim_key != claim_key.as_str()
        || (payload.is_prepared_refill
            && retire.owner_id.as_str() != layer2_core::warm_pool::SYSTEM_WARM_POOL_OWNER_ID)
        || [
            Some(payload.pool_id.as_str()),
            Some(payload.claim_name.as_str()),
            payload.last_known_sandbox_name.as_deref(),
        ]
        .into_iter()
        .flatten()
        .any(|value| value.trim().is_empty() || value.chars().any(char::is_control))
    {
        return Err(invalid());
    }
    let status = row.get_str("status").map_err(child_error)?;
    if status == OutboxStatus::Settled.as_str() {
        if store
            .outbox_debts()
            .reference_settled(tx, row, None)
            .await
            .map_err(super::debt_writer_error)?
        {
            let adopted = row
                .get_document("settlement")
                .ok()
                .and_then(|s| s.get_str("evidence_id").ok())
                == Some(POOL_CLAIM_ADOPTED_EVIDENCE);
            return Ok(if adopted {
                PriorPoolClaim::Adopted(Box::new(AdoptedPoolClaim {
                    op_id: op_id.to_owned(),
                    fence,
                    payload,
                }))
            } else {
                PriorPoolClaim::Settled
            });
        }
    } else if !row.contains_key("settlement") {
        if status == OutboxStatus::GuardPending.as_str() && !row.contains_key("claim") {
            return Ok(PriorPoolClaim::GuardPending(
                row.get_str("_id").map_err(child_error)?.to_owned(),
            ));
        }
        if status == OutboxStatus::Pending.as_str() || status == OutboxStatus::DeadLetter.as_str() {
            return Ok(PriorPoolClaim::Pending);
        }
    }
    Err(invalid())
}

// formal: open — Decode the exact selected origin with the existing BSON integer and lease decoders. Check the original acknowledgement before encoding the signed fence. | cma_core_store::retirement_slot_rules::retirement_slot_source
pub(in crate::store) fn slot_release_origin(
    parent: &Document,
    fresh: &crate::sandbox::native_retire::RetirementReceipt,
) -> Result<Document, ApplyError> {
    use cma_core_store::retirement_slot_rules::{
        retirement_slot_ack, retirement_slot_lease_allowed, retirement_slot_operation_allowed,
        retirement_slot_previous, retirement_slot_source, SlotField, SlotOperation,
        SlotOriginSource,
    };

    let invalid = || child_error("owner slot release authority is inconsistent");
    let released = match parent.get("owner_slot_released") {
        None => SlotField::Missing,
        Some(Bson::Null) => SlotField::Null,
        Some(Bson::Boolean(value)) => SlotField::Value(*value),
        Some(_) => SlotField::WrongType,
    };
    let acknowledged = slot_document(parent.get("quota_release_acknowledgement"));
    let selected = retirement_slot_source(
        released,
        slot_document(parent.get("owner_slot_release_origin")),
        parent.contains_key("quota_release_acknowledgement"),
        parent.get_str("status"),
        slot_document(parent.get("op_lease")),
    );
    let (operation, fence) = match selected {
        SlotOriginSource::Fresh => (Bson::from(&fresh.op_id), fresh.op_fence),
        SlotOriginSource::Stored(origin) => {
            let Some(op_id) = origin.get("op_id") else {
                return Err(invalid());
            };
            if !retirement_slot_operation_allowed(slot_operation(Some(op_id))) {
                return Err(invalid());
            }
            (op_id.clone(), positive_integer(origin, "op_fence")?)
        }
        SlotOriginSource::LegacyLease(stored) => {
            let lease: ActiveOpLease =
                mongodb::bson::deserialize_from_bson(Bson::Document(stored.clone()))
                    .map_err(child_error)?;
            if !retirement_slot_lease_allowed(lease.op_kind) {
                return Err(invalid());
            }
            let fence = super::retirement_origin_fence(parent, &lease)?;
            (Bson::String(lease.op_id), fence)
        }
        SlotOriginSource::LegacyCounter => {
            let work = parent
                .get_document("record")
                .and_then(|record| record.get_document("work"))
                .map_err(child_error)?;
            let fence = retirement_slot_previous(positive_integer(work, "next_fence")?)
                .ok_or_else(invalid)?;
            (Bson::Null, fence)
        }
        SlotOriginSource::Refused => return Err(invalid()),
    };
    let ack = match acknowledged {
        SlotField::Missing => SlotField::Missing,
        SlotField::Null => SlotField::Null,
        SlotField::WrongType => SlotField::WrongType,
        SlotField::Value(row) => SlotField::Value((
            slot_operation(row.get("op_id")),
            positive_integer(row, "origin_fence"),
        )),
    };
    if !retirement_slot_ack(slot_operation(Some(&operation)), fence, ack)? {
        return Err(invalid());
    }
    Ok(doc! { "op_id": operation, "op_fence": i64::try_from(fence).map_err(child_error)? })
}

// formal: no decision — Carry each document lookup's BSON shape as a distinct slot field.
fn slot_document(
    stored: Option<&Bson>,
) -> cma_core_store::retirement_slot_rules::SlotField<&Document> {
    use cma_core_store::retirement_slot_rules::SlotField;
    match stored {
        None => SlotField::Missing,
        Some(Bson::Null) => SlotField::Null,
        Some(Bson::Document(document)) => SlotField::Value(document),
        Some(_) => SlotField::WrongType,
    }
}

// formal: no decision — Carry each operation lookup's BSON shape as a distinct slot observation.
fn slot_operation(
    value: Option<&Bson>,
) -> cma_core_store::retirement_slot_rules::SlotOperation<'_> {
    use cma_core_store::retirement_slot_rules::SlotOperation;
    match value {
        None => SlotOperation::Missing,
        Some(Bson::Null) => SlotOperation::Null,
        Some(Bson::String(text)) => SlotOperation::Text(text),
        Some(_) => SlotOperation::WrongType,
    }
}

pub(super) struct ClosedHierarchy {
    pub deferred_agents: Option<super::batch_close::DeferredAgentsBatch>,
    pub pre_closed_agent_ids: Vec<AgentId>,
    pub workspace_writes: super::bulk_batch::RetirementWriteBatch,
    pub removed_workspace_ids: Vec<WorkspaceId>,
}

// formal: blocked — Finish Agent closure before staging Workspace writes and pool Claim activation. | MongoDB transaction scope | retire_agent_close retains the selected Agent IDs or deferred batch. The inherited Workspace and pool Claim plans have their own decisions. | sandbox::worker_tests::native_suspension_tests::retirement_tests::b5_mongo_contracts::unreachable_runtime_seals_every_child_command_trigger_and_three_debts
pub(super) async fn close_hierarchy(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    origin: &Origin,
    at: &str,
    now_ms: i64,
    member: &str,
    mut prefetch: Option<&mut RetirePrefetch>,
) -> Result<ClosedHierarchy, ApplyError> {
    let lease = ActiveOpLease::successor(
        None,
        origin.op_id.clone(),
        MajorOpKind::RetireSandbox,
        member.into(),
        now_ms,
    )
    .ok_or_else(|| child_error("invalid retirement child lease"))?;
    let lease = mongodb::bson::serialize_to_document(&lease).map_err(child_error)?;
    let (prefetched_agents, segmented_prefetch) = match prefetch.as_mut() {
        Some(prefetch) => (
            Some(std::mem::take(&mut prefetch.agents)),
            prefetch.segmented.take(),
        ),
        None => (None, None),
    };
    let closed_agents = Box::pin(super::capture::close_agents(
        store,
        scope,
        origin,
        at,
        &lease,
        prefetched_agents,
        segmented_prefetch,
    ))
    .await?;
    let (prefetched_children, pool_claim_guards) = match prefetch.as_mut() {
        Some(prefetch) => (
            Some((
                std::mem::take(&mut prefetch.worktrees),
                std::mem::take(&mut prefetch.workspaces),
            )),
            std::mem::take(&mut prefetch.pool_claim_guards_to_activate),
        ),
        None => (None, Vec::new()),
    };
    let mut workspace_writes = super::bulk_batch::RetirementWriteBatch::default();
    let removed_workspace_ids = scope
        .plan_retirement_workspaces(
            store,
            origin,
            at,
            &lease,
            prefetched_children,
            &mut workspace_writes,
        )
        .await?;
    workspace_writes.push_pool_claim_activations(
        &store.sandboxes.namespace().db,
        pool_claim_guards,
        now_ms,
    );
    let (deferred_agents, pre_closed_agent_ids) =
        cma_operation_runner::fenced_timeout::retire_children_rules::retire_agent_close(
            closed_agents,
        );
    Ok(ClosedHierarchy {
        deferred_agents,
        pre_closed_agent_ids,
        workspace_writes,
        removed_workspace_ids,
    })
}

pub(in crate::store) async fn plan_workspaces_and_worktrees(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    origin: &Origin,
    at: &str,
    lease: &Document,
    prefetched: Option<(Vec<Document>, Vec<Document>)>,
    batch: &mut super::bulk_batch::RetirementWriteBatch,
) -> Result<Vec<WorkspaceId>, ApplyError> {
    use super::bulk_batch::{WriteCheck, WriteErrorClass};

    let (prefetched_worktrees, prefetched_workspaces) = match prefetched {
        Some((worktrees, workspaces)) => (Some(worktrees), Some(workspaces)),
        None => (None, None),
    };
    let mut removed_workspace_ids = Vec::new();
    for (collection, is_workspace, cached) in [
        (&store.worktrees, false, prefetched_worktrees),
        (&store.workspaces, true, prefetched_workspaces),
    ] {
        let rows = match cached {
            Some(rows) => rows,
            None => {
                let mut cursor = collection
                    .find(doc! { "sandbox_id": origin.sandbox_id.as_str(), "status": { "$ne": "removed" } })
                    .session(&mut *tx)
                    .await
                    .map_err(ApplyError::Driver)?;
                let mut rows = Vec::new();
                while let Some(row) = cursor
                    .next(&mut *tx)
                    .await
                    .transpose()
                    .map_err(ApplyError::Driver)?
                {
                    rows.push(row);
                }
                rows
            }
        };
        let mut fallback = Vec::new();
        for row in rows {
            let id = row.get_str("_id").map_err(child_error)?;
            let update = child_status_fields(&row, origin, "removed")?;
            let fields = if is_workspace {
                let mut workspace =
                    crate::store::workspaces::read_workspace(&row).map_err(ApplyError::Domain)?;
                workspace.revision =
                    u64::try_from(update.get_i64("revision").map_err(child_error)?)
                        .map_err(child_error)?;
                workspace.status = WorkspaceStatus::Removed;
                workspace.removed_at = Some(at.into());
                workspace.failed = None;
                workspace.work.reset_schedule(at.into());
                crate::store::workspaces::workspace_replacement_fields(&workspace)
                    .map_err(ApplyError::Domain)?
            } else {
                update
            };
            if let Some(fence) = known_fence(&row) {
                let (_, filter, update_doc) =
                    super::batch_close::build_preempt_filter_and_set(id, fence, lease, fields)?;
                batch.push_update_one(
                    collection.namespace(),
                    filter,
                    update_doc,
                    false,
                    WriteCheck::MatchedOne,
                    WriteErrorClass::Default,
                );
            } else {
                fallback.push((id.to_owned(), fields));
            }
            if is_workspace {
                removed_workspace_ids.push(WorkspaceId(id.into()));
            }
        }
        for (id, fields) in fallback {
            preempt_resource(collection, tx, &id, lease, doc! { "$set": fields }).await?;
        }
    }
    Ok(removed_workspace_ids)
}

// formal: no decision — Project the lease field and its BSON integer value to cma_core_store::retirement_child_rules::child_known_fence.
pub(super) fn known_fence(row: &Document) -> Option<Option<u64>> {
    use cma_core_store::retirement_child_rules::{
        child_known_fence, ChildFenceObservation as Observed,
    };

    let observed = match row.get("op_lease") {
        None => Observed::LeaseMissing,
        Some(Bson::Null) => Observed::LeaseNull,
        Some(Bson::Document(lease)) => match lease.get("op_fence") {
            None => Observed::FenceMissing,
            Some(Bson::Null) => Observed::FenceNull,
            Some(Bson::Int32(value)) => Observed::FenceInt32(*value),
            Some(Bson::Int64(value)) => Observed::FenceInt64(*value),
            Some(_) => Observed::FenceWrongType,
        },
        Some(_) => Observed::LeaseWrongType,
    };
    child_known_fence(observed)
}

// formal: open — Encode the four fields selected by cma_core_store::retirement_child_rules::retirement_child_status_fields and convert its exact refusal to the existing application error.
pub(super) fn child_status_fields(
    row: &Document,
    origin: &Origin,
    status: &str,
) -> Result<Document, ApplyError> {
    use cma_core_store::retirement_child_rules::{
        retirement_child_status_fields, ChildStatusObservation, ChildStatusRefusal,
    };

    let observed = row
        .get_document("record")
        .map(|record| ChildStatusObservation {
            outer_owner: row.get_str("owner"),
            record_owner: record.get_str("owner"),
            record_sandbox: record.get_str("sandbox_id"),
            id: (row.get("_id"), record.get("id")),
            status: (row.get("status"), record.get("status")),
            mirror_revision: (row.get("revision"), record.get("revision")),
            revision: row.get_i64("revision"),
        });
    let fields = retirement_child_status_fields(
        observed,
        origin.owner_id.as_str(),
        origin.sandbox_id.as_str(),
        status,
        |outer, inner| outer == inner,
    )
    .map_err(|error| match error {
        ChildStatusRefusal::Decode(error) => child_error(error),
        ChildStatusRefusal::Lineage => child_error("retirement child lineage disagrees"),
        ChildStatusRefusal::RevisionOverflow => child_error("retirement child revision overflow"),
    })?;
    Ok(doc! {
        (fields.status.0): fields.status.1,
        (fields.record_status.0): fields.record_status.1,
        (fields.revision.0): fields.revision.1,
        (fields.record_revision.0): fields.record_revision.1,
    })
}

pub(super) async fn preempt_resource(
    collection: &Collection<Document>,
    tx: &mut ClientSession,
    id: &str,
    lease: &Document,
    mutation: Document,
) -> Result<u64, ApplyError> {
    match preempt_with_fence(collection, tx, id, lease.clone(), mutation)
        .await
        .map_err(|error| match error {
            GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
            GuardedWriteError::Invalid(error) => child_error(error),
        })? {
        PreemptionOutcome::Applied { fence } => Ok(fence),
        _ => Err(ApplyError::Domain(SandboxStoreError::Conflict)),
    }
}

pub(super) fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

impl MongoSandboxStore {
    pub(in crate::store) async fn read_retirement_receipt(
        &self,
        context: &'static str,
        predicate: Document,
    ) -> std::result::Result<Option<Document>, SandboxStoreError> {
        use crate::store::sandbox_mongo::wait_for_reconciliation;

        wait_for_reconciliation(context, self.core().retirement_receipt_reader(predicate))
            .await
            .map_err(SandboxStoreError::Unavailable)?
    }
}

#[cfg(test)]
mod child_status_tests {
    use super::*;

    #[test]
    fn exact_bson_lease_shape_defines_whether_the_fence_is_known() {
        assert_eq!(known_fence(&doc! {}), Some(None));
        assert_eq!(known_fence(&doc! {"op_lease": Bson::Null}), Some(None));
        assert_eq!(
            known_fence(&doc! {"op_lease": {"op_fence": 0_i32}}),
            Some(Some(0))
        );
        assert_eq!(
            known_fence(&doc! {"op_lease": {"op_fence": 9_i64}}),
            Some(Some(9))
        );
        for row in [
            doc! {"op_lease": "malformed"},
            doc! {"op_lease": {}},
            doc! {"op_lease": {"op_fence": Bson::Null}},
            doc! {"op_lease": {"op_fence": 9.0}},
            doc! {"op_lease": {"op_fence": -1_i64}},
        ] {
            assert_eq!(known_fence(&row), None);
        }
    }

    #[test]
    fn exact_bson_child_fields_require_lineage_before_strict_int64_revision() {
        let sandbox_id = layer2_core::SandboxId("sandbox-fixture".into());
        let origin = Origin {
            resource: crate::store::outbox_debts::DebtResource::Sandbox(sandbox_id.clone()),
            sandbox_id,
            owner_id: layer2_core::SubjectId("owner-fixture".into()),
            op_id: "retire-fixture".into(),
            op_fence: 2,
            write_fence: 3,
        };
        let row = doc! {
            "_id": "workspace-fixture", "owner": "owner-fixture", "status": "removing", "revision": 7_i64,
            "record": {"id": "workspace-fixture", "owner": "owner-fixture", "sandbox_id": "sandbox-fixture",
                "status": "removing", "revision": 7_i64},
        };
        assert_eq!(
            child_status_fields(&row, &origin, "removed").unwrap(),
            doc! {"status": "removed", "record.status": "removed", "revision": 8_i64, "record.revision": 8_i64}
        );
        for (field, value) in [
            ("owner", "foreign-owner"),
            ("sandbox_id", "foreign-sandbox"),
            ("id", "foreign-id"),
            ("status", "foreign-status"),
        ] {
            let mut foreign = row.clone();
            foreign.insert("revision", 7_i32);
            let record = foreign.get_document_mut("record").unwrap();
            record.insert("revision", 7_i32);
            record.insert(field, value);
            assert!(
                matches!(
                    child_status_fields(&foreign, &origin, "removed"),
                    Err(ApplyError::Domain(SandboxStoreError::Corrupt(message)))
                        if message == "retirement child lineage disagrees"
                ),
                "{field}"
            );
        }
        let mut absent_mirrors = row.clone();
        for (outside, inside) in [("_id", "id"), ("status", "status")] {
            absent_mirrors.remove(outside);
            absent_mirrors
                .get_document_mut("record")
                .unwrap()
                .remove(inside);
        }
        assert_eq!(
            child_status_fields(&absent_mirrors, &origin, "removed").unwrap(),
            doc! {"status": "removed", "record.status": "removed", "revision": 8_i64, "record.revision": 8_i64}
        );
        let mut bad = row.clone();
        bad.insert("revision", 7_i32);
        assert!(matches!(
            child_status_fields(&bad, &origin, "removed"),
            Err(ApplyError::Domain(SandboxStoreError::Corrupt(message)))
                if message == "retirement child lineage disagrees"
        ));
        bad.get_document_mut("record")
            .unwrap()
            .insert("revision", 7_i32);
        let expected = bad.get_i64("revision").unwrap_err().to_string();
        assert!(matches!(
            child_status_fields(&bad, &origin, "removed"),
            Err(ApplyError::Domain(SandboxStoreError::Corrupt(message))) if message == expected
        ));
        bad.insert("revision", i64::MAX);
        bad.get_document_mut("record")
            .unwrap()
            .insert("revision", i64::MAX);
        assert!(matches!(
            child_status_fields(&bad, &origin, "removed"),
            Err(ApplyError::Domain(SandboxStoreError::Corrupt(message)))
                if message == "retirement child revision overflow"
        ));
    }
}

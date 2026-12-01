//! Fresh delivery, retirement and exact checked-snapshot fences.
use super::{context::Context, *};
use crate::sandbox::native_retire::RetireTarget;
use crate::store::{
    account_deletions::fence_subject_in_session,
    durability::majority_collection,
    outbox_debts::{DebtWriter, OutboxDebtStore, WriterError},
    sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome, MongoSandboxStore},
    sandbox_transactions::{atomic_retire::retirement_allows_removal, ApplyError},
    transaction_terminal::GuardedTerminal as _,
};
use cma_service_migrations::lifecycle_v2::OUTBOX_DEBTS;
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind, SandboxStatus as LifecycleSandboxStatus},
    SandboxStatus,
};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession,
};

pub(super) fn unsettled_billing(row: &Document) -> bool {
    row.get("pending")
        .is_some_and(|value| !matches!(value, Bson::Null))
        || row
            .get_array("windows")
            .is_ok_and(|windows| !windows.is_empty())
}
pub(super) fn undelivered(row: &Document, enabled: bool) -> bool {
    row.get_bool("billing_delivered").ok() != Some(true)
        && (enabled
            || row
                .get("billing_claim")
                .is_some_and(|claim| !matches!(claim, Bson::Null)))
}
pub(super) fn usage_filter(enabled: bool) -> Document {
    if enabled {
        doc! {"billing_delivered":true}
    } else {
        doc! {"$or":[{"billing_claim":Bson::Null},{"billing_delivered":true}]}
    }
}
pub(super) async fn billing_page(
    db: &Database,
    contexts: &[Context],
    cursor: &mut Cursor,
) -> Result<(), Error> {
    for context in contexts {
        if majority_collection::<Document>(db,"sandbox_billing_state").find_one(doc! {
            "owner_id":&context.subject,"_id":{"$nin":context.protected.iter().collect::<Vec<_>>()},
            "$or":[{"pending":{"$exists":true,"$ne":Bson::Null}},{"windows.0":{"$exists":true}}]
        }).projection(doc! {"_id":1}).await?.is_some() {
            return Err(Error::blocked(&context.subject, ErasureBlock::BillingSettlementPending));
        }
    }
    cursor.billing_checked = true;
    Ok(())
}
pub(super) async fn preflight(
    db: &Database,
    targets: &[Target<'_>],
    contexts: &[Context],
    now: &str,
    options: Options<'_>,
    billing_checked: bool,
    batch: &mut Batch,
) -> Result<(), Error> {
    for context in contexts {
        let target = targets
            .iter()
            .find(|target| target.subject.as_str() == context.subject)
            .ok_or(Error::InvalidRecord("erasure cohort"))?;
        let ids = context.ids(catalog::InventorySet::Sandboxes);
        if !billing_checked && !ids.is_empty() {
            let billing = majority_collection::<Document>(db, "sandbox_billing_state")
                .find_one(doc! {"_id":{"$in":&ids},"$or":[
                    {"pending":{"$exists":true,"$ne":Bson::Null}}, {"windows.0":{"$exists":true}}
                ]})
                .projection(doc! {"_id":1})
                .await?;
            if billing.is_some() {
                return Err(Error::blocked(
                    &context.subject,
                    ErasureBlock::BillingSettlementPending,
                ));
            }
        }
        let mut event_filter = doc! {
            "$or":[{"owner":&context.subject},{"sandbox_id":{"$in":&ids}}],
            "billing_delivered":{"$ne":true},
            "sandbox_id":{"$nin":context.protected.iter().collect::<Vec<_>>()}
        };
        if !options.billing_enabled {
            event_filter.insert("billing_claim", doc! {"$exists":true,"$ne":Bson::Null});
        }
        if !billing_checked
            && majority_collection::<Document>(db, "sandbox_usage_events")
                .find_one(event_filter)
                .await?
                .is_some()
        {
            return Err(Error::blocked(
                &context.subject,
                ErasureBlock::BillingSettlementPending,
            ));
        }
        for row in &context.sandboxes {
            let sandbox = super::super::sandboxes::read_sandbox(row)
                .map_err(|_| Error::InvalidRecord("sandboxes").attribute(&context.subject))?;
            if super::sandbox_claims::archive_holds(row) {
                return Err(Error::blocked(
                    &context.subject,
                    ErasureBlock::RetirementArchiveHold {
                        sandbox_id: sandbox.id.as_str().into(),
                    },
                ));
            }
            if sandbox.status != SandboxStatus::Retired || !lease_expired(&sandbox, now) {
                batch.waiting = true;
            }
            if retirement_lease(row)?.is_some() {
                continue;
            }
            let keys: BTreeSet<_> = sandbox
                .credential
                .revoke_debt
                .iter()
                .map(|debt| debt.provider_key_id.clone())
                .chain(
                    sandbox
                        .credential
                        .current
                        .iter()
                        .map(|key| key.provider_key_id.clone()),
                )
                .chain(
                    sandbox
                        .credential
                        .pending
                        .iter()
                        .map(|key| key.provider_key_id.clone()),
                )
                .filter(|id| !target.inventory.pending_key_ids.contains(id))
                .collect();
            if !keys.is_empty() {
                batch
                    .pending_key_ids
                    .entry(context.subject.clone())
                    .or_default()
                    .extend(keys);
                batch.waiting = true;
            }
        }
        if !check_owner_settlement(db, target.subject, context).await? {
            batch.waiting = true;
        }
    }
    batch.has_more |= batch.waiting;
    Ok(())
}

async fn check_owner_settlement(
    db: &Database,
    owner: &SubjectId,
    context: &Context,
) -> Result<bool, Error> {
    let mut session = db.client().start_session().await?;
    start_transaction(&mut session).await?;
    let result = check_owner_in_session(db, &mut session, owner, context).await;
    match result {
        Ok(true) => match commit_transaction(&mut session).await {
            CommitOutcome::Committed => Ok(true),
            CommitOutcome::Retry(error)
            | CommitOutcome::Unknown(error)
            | CommitOutcome::Failed(error) => Err(error.into()),
        },
        refused => {
            session.abort_guarded().await?;
            refused
        }
    }
}

async fn check_owner_in_session(
    db: &Database,
    session: &mut ClientSession,
    owner: &SubjectId,
    context: &Context,
) -> Result<bool, Error> {
    let debts = OutboxDebtStore::new(db);
    if !debts
        .settled_for_owner(session, owner)
        .await
        .map_err(debt_error)?
        .is_closed()
    {
        return Ok(false);
    }
    for row in &context.sandboxes {
        if let Some(lease) = retirement_lease(row)? {
            if !settled_retirement(db, session, owner, row, &lease).await? {
                return Ok(false);
            }
        }
    }
    let pending_offset = majority_collection::<Document>(db, "sandboxes")
        .find_one(doc! {
            "owner": owner.as_str(), "owner_slot_released": true,
            "quota_release_acknowledgement": {"$exists": false},
        })
        .projection(doc! {"_id": 1})
        .session(&mut *session)
        .await?
        .is_some();
    if pending_offset {
        if !fence_subject_in_session(db, owner, session).await? {
            return Err(Error::blocked(
                owner.as_str(),
                ErasureBlock::OwnerAuthorityUnavailable,
            ));
        }
        debts
            .offset_quota_release(session, owner)
            .await
            .map_err(debt_error)?;
    }
    Ok(true)
}

pub(super) fn retirement_lease(row: &Document) -> Result<Option<ActiveOpLease>, Error> {
    let lease = row
        .get("op_lease")
        .filter(|lease| **lease != Bson::Null)
        .map(|lease| mongodb::bson::deserialize_from_bson::<ActiveOpLease>(lease.clone()))
        .transpose()
        .map_err(|_| Error::InvalidRecord("sandbox operation lease"))?;
    if lease
        .as_ref()
        .is_some_and(|lease| lease.op_kind == MajorOpKind::RetireSandbox)
    {
        return Ok(lease);
    }
    let native_evidence = [
        "retirement_seal",
        "retirement_expected_debt_groups",
        "retirement_no_effect_proofs",
        "retirement_preemption",
    ]
    .iter()
    .any(|field| row.contains_key(*field));
    if native_evidence || (lease.is_some() && row.get_str("status").ok() == Some("retired")) {
        return Err(Error::InvalidRecord("retirement lease"));
    }
    Ok(None)
}

pub(super) async fn settled_retirement(
    db: &Database,
    session: &mut ClientSession,
    owner: &SubjectId,
    row: &Document,
    lease: &ActiveOpLease,
) -> Result<bool, Error> {
    if row.get_str("status").ok() != Some(LifecycleSandboxStatus::Retired.as_str()) {
        return Ok(false);
    }
    let invalid = |_| Error::InvalidRecord("retirement settlement").attribute(owner.as_str());
    let sandbox = layer2_core::SandboxId::new(row.get_str("_id").map_err(invalid)?);
    let shard = row
        .get_i64("shard_id")
        .or_else(|_| row.get_i32("shard_id").map(i64::from));
    if shard.ok() != Some(i64::from(layer2_core::sandbox_shard_id(sandbox.as_str()))) {
        return Ok(false);
    }
    let store = MongoSandboxStore::audit_handles(db.client(), db.name());
    let target = RetireTarget {
        sandbox_id: &sandbox,
        owner,
        op_id: &lease.op_id,
        write_fence: lease.op_fence,
    };
    retirement_allows_removal(&store, session, &target, None)
        .await
        .map_err(|error| match error {
            ApplyError::Driver(error) => error.into(),
            ApplyError::Domain(error) => Error::Store(format!("retirement erasure: {error}")),
        })
}

pub(super) fn debt_error(error: WriterError) -> Error {
    match error {
        WriterError::Mongo(error) => error.into(),
        other => Error::Store(format!("outbox debt settlement: {other}")),
    }
}

/// Remove a bounded owner page only after every surviving debt still proves closure.
/// A transferred guard and its successor are deleted in the same transaction.
pub(super) async fn erase_debt_page(
    db: &Database,
    context: &Context,
) -> Result<Option<u64>, Error> {
    let mut session = db.client().start_session().await?;
    start_transaction(&mut session).await?;
    let result = erase_debt_page_in_session(db, &mut session, context).await;
    match result {
        Ok(Some(count)) => match commit_transaction(&mut session).await {
            CommitOutcome::Committed => Ok(Some(count)),
            CommitOutcome::Retry(error)
            | CommitOutcome::Unknown(error)
            | CommitOutcome::Failed(error) => Err(error.into()),
        },
        refused => {
            session.abort_guarded().await?;
            refused
        }
    }
}

async fn erase_debt_page_in_session(
    db: &Database,
    session: &mut ClientSession,
    context: &Context,
) -> Result<Option<u64>, Error> {
    let owner = SubjectId::new(context.subject.clone());
    if !OutboxDebtStore::new(db)
        .settled_for_owner(session, &owner)
        .await
        .map_err(debt_error)?
        .is_closed()
    {
        return Ok(None);
    }
    let rows = majority_collection::<Document>(db, OUTBOX_DEBTS);
    let protected: Vec<_> = context.protected.iter().collect();
    let scope = doc! {
        "owner_id": owner.as_str(), "status": "settled",
        "sandbox_id": {"$nin": &protected}, "resource_id": {"$nin": &protected},
    };
    let mut cursor = rows
        .find(scope.clone())
        .projection(doc! {
            "_id": 1, "sandbox_id": 1, "source_guard": 1,
            "retirement_successor.key": 1, "guard_resolution.successor_key": 1,
        })
        .hint(mongodb::options::Hint::Keys(doc! {"owner_id": 1, "_id": 1}))
        .sort(doc! {"_id": 1})
        // Each checked row has at most one companion, so the delete stays below 500 IDs.
        .limit(250)
        .session(&mut *session)
        .await?;
    let mut ids = BTreeSet::new();
    let mut parents = BTreeSet::new();
    while let Some(row) = cursor.next(&mut *session).await.transpose()? {
        ids.insert(
            row.get_str("_id")
                .map_err(|_| Error::InvalidRecord(OUTBOX_DEBTS))?
                .to_owned(),
        );
        parents.insert(
            row.get_str("sandbox_id")
                .map_err(|_| Error::InvalidRecord(OUTBOX_DEBTS))?
                .to_owned(),
        );
        // The owner-wide check verified both directions and exact parent lineage.
        for path in [
            "source_guard",
            "retirement_successor.key",
            "guard_resolution.successor_key",
        ] {
            if let Some(key) = super::context::value(&row, path).and_then(Bson::as_str) {
                ids.insert(key.to_owned());
            }
        }
    }
    if ids.is_empty() {
        return Ok(Some(0));
    }
    if majority_collection::<Document>(db, "sandboxes")
        .find_one(doc! {"_id": {"$in": parents.into_iter().collect::<Vec<_>>()}})
        .projection(doc! {"_id": 1})
        .session(&mut *session)
        .await?
        .is_some()
    {
        return Ok(None);
    }
    let ids: Vec<_> = ids.into_iter().collect();
    let deleted = rows
        .delete_many(doc! {"$and": [&scope, &doc! {"_id": {"$in": &ids}}]})
        .session(session)
        .await?
        .deleted_count;
    Ok((deleted == ids.len() as u64).then_some(deleted))
}

fn lease_expired(sandbox: &layer2_core::sandbox::Sandbox, now: &str) -> bool {
    let now = mongodb::bson::DateTime::parse_rfc3339_str(now).ok();
    sandbox.work.lease.as_ref().is_none_or(|lease| matches!((mongodb::bson::DateTime::parse_rfc3339_str(&lease.expires_at).ok(),now),(Some(expiry),Some(now)) if expiry <= now))
}
pub(super) fn sandbox_filter(
    contexts: &[Context],
    ids: &[Bson],
    now: &str,
) -> Result<Document, Error> {
    let mut clauses = vec![];
    for (context, row) in contexts
        .iter()
        .flat_map(|context| context.sandboxes.iter().map(move |row| (context, row)))
        .filter(|(_, row)| row.get("_id").is_some_and(|id| ids.contains(id)))
    {
        let sandbox = super::super::sandboxes::read_sandbox(row)
            .map_err(|_| Error::InvalidRecord("sandboxes"))?;
        if sandbox.status != layer2_core::sandbox::SandboxStatus::Retired
            || !lease_expired(&sandbox, now)
        {
            continue;
        }
        let mut filter = retired_sandbox_fence(row, &sandbox)?;
        if let Some(claim) = &context.sandbox_claim {
            filter.insert(
                super::sandbox_claims::FIELD,
                super::sandbox_claims::exact(claim),
            );
        } else {
            filter = super::sandbox_claims::without_claim(filter);
        }
        clauses.push(filter);
    }
    Ok(if clauses.is_empty() {
        doc! {"_id":{"$in":[]}}
    } else {
        doc! {"_id":{"$in":ids},"$or":clauses}
    })
}

pub(super) fn retired_sandbox_fence(
    row: &Document,
    sandbox: &layer2_core::sandbox::Sandbox,
) -> Result<Document, Error> {
    // Match the exact lease whose expiry passed the parsed-instant check.
    let lease = super::context::value(row, "record.work.lease")
        .cloned()
        .unwrap_or(Bson::Null);
    let revision = row
        .get("revision")
        .cloned()
        .ok_or(Error::InvalidRecord("sandboxes"))?;
    let record_revision =
        i64::try_from(sandbox.revision).map_err(|_| Error::InvalidRecord("sandboxes"))?;
    Ok(super::super::sandbox_quarantine::exclude(doc! {
        "_id": sandbox.id.as_str(),
        "owner": sandbox.owner.as_str(),
        "revision": revision,
        "record.revision": record_revision,
        "status": "retired",
        "record.status": "retired",
        "record.work.lease": {"$eq": lease},
        "op_lease": {"$eq": row.get("op_lease").cloned().unwrap_or(Bson::Null)},
    }))
}
pub(super) fn billing_filter(rows: &[Document], ids: &[Bson]) -> Document {
    let clauses: Vec<_> = rows
        .iter()
        .filter(|row| row.get("_id").is_some_and(|id| ids.contains(id)))
        .map(|row| {
            let mut filter = doc! {"_id":row.get("_id").unwrap().clone()};
            for field in [
                "revision", "pending", "windows", "current", "stopped", "owner_id",
            ] {
                filter.insert(
                    field,
                    doc! {"$eq":row.get(field).cloned().unwrap_or(Bson::Null)},
                );
            }
            filter
        })
        .collect();
    doc! {"_id":{"$in":ids},"$or":clauses}
}

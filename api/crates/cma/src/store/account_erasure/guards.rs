//! Fresh delivery, retirement and exact checked-snapshot fences.
use super::{context::Context, retirement_deferral::RemovalHold, *};
use crate::store::{
    durability::majority_collection,
    outbox_debts::{OutboxDebtStore, WriterError},
    sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome},
    transaction_terminal::GuardedTerminal as _,
};
use cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS;
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind},
    SandboxCredentialState, SandboxStatus,
};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession,
};

mod lease_rules;
#[cfg(test)]
mod lease_tests;
mod preflight_rules;
#[cfg(test)]
mod preflight_tests;
mod rules;
#[cfg(test)]
mod rules_tests;
mod settlement_rules;
#[cfg(test)]
mod settlement_tests;
mod usage_rules;
#[cfg(test)]
mod usage_tests;

pub(in crate::store) use settlement_rules::Removal;
pub(super) use settlement_rules::{retirement_credential_outcome, RetirementCredentialWork};

const BILLING: &str = "sandbox_billing_state";
const USAGE: &str = "sandbox_usage_events";

/// What keeps this billing row, or nothing when it is settled.
pub(super) fn billing_hold(row: &Document) -> Option<ErasureBlock> {
    let pending = row
        .get("pending")
        .is_some_and(|value| !matches!(value, Bson::Null));
    rules::billing_hold(
        pending,
        row.get_array("windows").ok().map(Vec::len),
        ErasureBlock::BillingSettlementPending,
        ErasureBlock::CorruptRecord {
            collection: BILLING.into(),
        },
    )
}
/// Name a damaged row for its repair. The block that the account keeps names only the collection.
pub(super) fn report_billing(row: &Document) -> Option<ErasureBlock> {
    report(row, billing_hold(row))
}
fn report(row: &Document, hold: Option<ErasureBlock>) -> Option<ErasureBlock> {
    if let Some(ErasureBlock::CorruptRecord { collection }) = &hold {
        let id = row.get_str("_id").unwrap_or("unreadable");
        tracing::error!(row = id, %collection, "Account erasure holds a damaged row");
    }
    hold
}
/// The stored value itself. Query equality also matches an element of an array, and null an
/// undefined value.
fn scalar(value: Bson) -> Document {
    doc! {"$eq":value,"$not":{"$type":["array","undefined"]}}
}
/// The rows that `billing_hold` keeps, as a query.
fn held_billing() -> [Document; 3] {
    [
        doc! {"$nor":[{"pending":scalar(Bson::Null)}]},
        doc! {"windows.0":{"$exists":true}},
        doc! {"windows":{"$not":{"$type":"array"}}},
    ]
}
/// Name what keeps one held billing row. A row that the query found holds in any case.
async fn first_held_billing(
    db: &Database,
    mut filter: Document,
) -> Result<Option<ErasureBlock>, Error> {
    filter.insert("$or", held_billing().to_vec());
    let row = majority_collection::<Document>(db, BILLING)
        .find_one(filter)
        .projection(doc! {"_id":1,"pending":1,"windows":1})
        .await?;
    Ok(row.map(|row| report_billing(&row).unwrap_or(ErasureBlock::BillingSettlementPending)))
}
/// What keeps this usage event, or nothing when billing no longer needs it.
// formal: core — Read the delivery and the claim as they are stored. | store::account_erasure::guards::usage_rules::usage_hold
pub(super) fn usage_hold(row: &Document, enabled: bool) -> Option<ErasureBlock> {
    let claim = row.get("billing_claim");
    usage_rules::usage_hold(
        row.get("billing_delivered").map(Bson::as_bool),
        enabled,
        claim.is_some_and(|claim| !matches!(claim, Bson::Null)),
        ErasureBlock::BillingSettlementPending,
        ErasureBlock::CorruptRecord {
            collection: USAGE.into(),
        },
    )
}
/// Name a damaged event for its repair, like `report_billing`.
pub(super) fn report_usage(row: &Document, enabled: bool) -> Option<ErasureBlock> {
    report(row, usage_hold(row, enabled))
}
/// The events that `usage_hold` lets go, as a query. It fences a change after the rule was asked.
// formal: core — Render the checked delivery policy into the corresponding BSON predicate. | store::account_erasure::guards::usage_rules::usage_delete_policy
pub(super) fn usage_filter(enabled: bool) -> Document {
    use usage_rules::UsageDeletePolicy;

    let delivered = doc! {"billing_delivered":scalar(Bson::Boolean(true))};
    match usage_rules::usage_delete_policy(enabled) {
        UsageDeletePolicy::Delivered => delivered,
        UsageDeletePolicy::DeliveredOrUnclaimed => {
            doc! {"$or":[{"billing_claim":scalar(Bson::Null)},delivered]}
        }
    }
}
pub(super) async fn billing_page(
    db: &Database,
    contexts: &[Context],
    cursor: &mut Cursor,
) -> Result<(), Error> {
    for context in contexts {
        let protected: Vec<_> = context.protected.iter().collect();
        let owned = doc! {"owner_id":&context.subject,"_id":{"$nin":protected}};
        if let Some(hold) = first_held_billing(db, owned).await? {
            return Err(Error::blocked(&context.subject, hold));
        }
    }
    cursor.billing_checked = true;
    Ok(())
}
// formal: core — Preserve preflight billing and hold order, and carry only the missing keys of each readable legacy Sandbox. | MongoDB owner reads and BTreeSet | Use the existing held-usage selector and deduplicate the exact current, pending and revocation keys in their owning cohort. | store::account_erasure::guards::preflight_rules::preflight_progress
pub(super) async fn preflight(
    db: &Database,
    targets: &[Target<'_>],
    contexts: &[Context],
    now: &str,
    options: Options<'_>,
    billing_checked: bool,
    batch: &mut Batch,
) -> Result<(), Error> {
    use preflight_rules::{
        append_pending_keys, legacy_credentials, preflight_progress, sandbox_preflight,
        BillingReads, LegacyCredentialProbe, PreflightObservation, SandboxPreflight,
    };

    let prior_waiting = batch.waiting;
    let prior_has_more = batch.has_more;
    let mut observations = Vec::new();
    let result = async {
        for context in contexts {
            let target = targets
                .iter()
                .find(|target| target.subject.as_str() == context.subject)
                .ok_or(Error::InvalidRecord("erasure cohort"))?;
            super::sandbox_claims::acknowledge_owner_release(db, target.subject).await?;
            let ids = context.ids(catalog::InventorySet::Sandboxes);
            let read_usage = match preflight_rules::billing_reads(billing_checked, ids.is_empty()) {
                BillingReads::Skip => false,
                BillingReads::Usage => true,
                BillingReads::LinkedThenUsage => {
                    if let Some(hold) = first_held_billing(db, doc! {"_id":{"$in":&ids}}).await? {
                        return Err(Error::blocked(&context.subject, hold));
                    }
                    true
                }
            };
            if read_usage {
                let held_events = doc! {
                    "$or":[{"owner":&context.subject},{"sandbox_id":{"$in":&ids}}],
                    "$nor":[usage_filter(options.billing_enabled)],
                    "sandbox_id":{"$nin":context.protected.iter().collect::<Vec<_>>()}
                };
                let held = majority_collection::<Document>(db, USAGE)
                    .find_one(held_events)
                    .await?;
                if let Some(row) = held {
                    return Err(Error::blocked(
                        &context.subject,
                        report_usage(&row, options.billing_enabled)
                            .unwrap_or(ErasureBlock::BillingSettlementPending),
                    ));
                }
            }
            for row in &context.sandboxes {
                let sandbox = super::super::sandboxes::read_sandbox(row)
                    .map_err(|_| Error::InvalidRecord("sandboxes").attribute(&context.subject))?;
                released_owner_slot(row).map_err(|error| error.attribute(&context.subject))?;
                let archive = super::sandbox_claims::archive_holds(row);
                // A direct archive hold already decides the row, before the remaining checks.
                let (remains, unfinished) = if archive {
                    (false, false)
                } else {
                    let hold = super::retirement_deferral::removal_hold(row, &sandbox);
                    (
                        hold == Some(RemovalHold::Remains),
                        sandbox_waits(&sandbox, now),
                    )
                };
                match sandbox_preflight(archive, remains, unfinished) {
                    SandboxPreflight::ArchiveHold => {
                        return Err(Error::blocked(
                            &context.subject,
                            ErasureBlock::RetirementArchiveHold {
                                sandbox_id: sandbox.id.as_str().into(),
                            },
                        ));
                    }
                    SandboxPreflight::PhysicalHold => {
                        tracing::error!(row = %sandbox.id, collection = "sandboxes", "Account erasure holds a damaged row");
                        return Err(Error::blocked(
                            &context.subject,
                            ErasureBlock::HomeNotFinal {
                                sandbox_id: sandbox.id.as_str().into(),
                            },
                        ));
                    }
                    SandboxPreflight::InspectLease { waiting } => {
                        observations.push(PreflightObservation::SandboxUnfinished(waiting));
                    }
                }
                let lease =
                    retirement_lease(row).map_err(|error| error.attribute(target.subject.as_str()))?;
                if matches!(
                    legacy_credentials(lease.is_some()),
                    LegacyCredentialProbe::Skip
                ) {
                    continue;
                }
                let keys = keys_from_legacy_credential(
                    &sandbox.credential,
                    &target.inventory.pending_key_ids,
                );
                if !keys.is_empty() {
                    append_pending_keys(
                        batch
                            .pending_key_ids
                            .entry(context.subject.clone())
                            .or_default(),
                        &keys,
                    );
                }
                observations.push(PreflightObservation::PendingKeys(keys.len()));
            }
            let settled = check_owner_settlement(db, target.subject, context).await?;
            observations.push(PreflightObservation::OwnerSettled(settled));
        }
        Ok(())
    }.await;
    let progress = preflight_progress(prior_waiting, prior_has_more, &observations);
    batch.waiting = progress.waiting;
    result?;
    batch.has_more = progress.has_more;
    Ok(())
}

// formal: core — Project all three custody sources. Sort and deduplicate the checked selection for this Sandbox. | BTreeSet | Preserve ordinary String ordering and uniqueness. | store::account_erasure::guards::preflight_rules::select_legacy_keys
fn keys_from_legacy_credential(
    credential: &SandboxCredentialState,
    retained: &[String],
) -> Vec<String> {
    let revocations: Vec<_> = credential
        .revoke_debt
        .iter()
        .map(|debt| debt.provider_key_id.as_str())
        .collect();
    let current = credential
        .current
        .as_ref()
        .map(|key| key.provider_key_id.as_str());
    let pending = credential
        .pending
        .as_ref()
        .map(|key| key.provider_key_id.as_str());
    let ordered: BTreeSet<_> =
        preflight_rules::select_legacy_keys(current, pending, &revocations, retained)
            .into_iter()
            .flatten()
            .collect();
    ordered.into_iter().map(str::to_owned).collect()
}

#[cfg(test)]
#[test]
fn projects_both_credential_slots_and_all_debt_before_sorting() {
    use serde_json::json;

    let authority = |id| {
        json!({
            "generation": 1, "provider_key_id": id, "provider_state_version": 1,
            "issued_at": "", "expires_at": "", "grant_fingerprint": ""
        })
    };
    let credential: SandboxCredentialState = serde_json::from_value(json!({
        "key_generation": 1, "delivered": false, "sign_in": "not_required",
        "current": authority("current"), "pending": authority("pending"),
        "revoke_debt": [
            {"provider_key_id": "a", "queued_at": ""},
            {"provider_key_id": "a", "queued_at": ""},
            {"provider_key_id": "already-recorded", "queued_at": ""},
            {"provider_key_id": "z", "queued_at": ""},
        ],
    }))
    .unwrap();
    let retained = ["already-recorded".to_owned()];
    assert_eq!(
        keys_from_legacy_credential(&credential, &retained),
        ["a", "current", "pending", "z"],
    );
}

// formal: core — Follow the checked settlement plan with the matching terminal operation and return its value only after success. | store::account_erasure::guards::settlement_rules::settlement_plan
pub(super) async fn check_owner_settlement(
    db: &Database,
    owner: &SubjectId,
    context: &Context,
) -> Result<bool, Error> {
    let mut session = db.client().start_session().await?;
    start_transaction(&mut session).await?;
    use settlement_rules::{settlement_plan, SettlementPlan};

    let result = check_owner_in_session(db, &mut session, owner, context).await;
    match settlement_plan(result) {
        SettlementPlan::Commit { settled } => match commit_transaction(&mut session).await {
            CommitOutcome::Committed => Ok(settled),
            CommitOutcome::Retry(error)
            | CommitOutcome::Unknown(error)
            | CommitOutcome::Failed(error) => Err(error.into()),
        },
        SettlementPlan::Abort { result } => {
            session.abort_guarded().await?;
            result
        }
    }
}

// formal: core — Follow the proved next action using the owner’s retained debt gate and the actual prior Sandbox outcome. | store::account_erasure::guards::settlement_rules::owner_settlement_next
async fn check_owner_in_session(
    db: &Database,
    session: &mut ClientSession,
    owner: &SubjectId,
    context: &Context,
) -> Result<Removal, Error> {
    use super::retirement_deferral::{erasure_error, qualify};
    use settlement_rules::{owner_settlement_next, OwnerSettlementNext};

    let debts = OutboxDebtStore::new(db)
        .erasure_closed_for_owner(session, owner)
        .await
        .map_err(debt_error)?;
    let mut remaining = context.sandboxes.iter();
    let mut observed = None;
    loop {
        match owner_settlement_next(debts.is_closed(), observed, remaining.len()) {
            OwnerSettlementNext::Finish(outcome) => return Ok(outcome),
            OwnerSettlementNext::ReadSandbox => {
                let row = remaining
                    .next()
                    .ok_or(Error::InvalidRecord("Sandbox settlement scan"))?;
                let sandbox = crate::store::sandboxes::read_sandbox(row)
                    .map_err(|_| Error::InvalidRecord("sandboxes").attribute(owner.as_str()))?;
                let outcome = qualify(db, session, row, &sandbox)
                    .await
                    .map_err(|error| erasure_error(error).attribute(owner.as_str()))?;
                observed = Some(outcome);
            }
        }
    }
}

pub(super) fn released_owner_slot(row: &Document) -> Result<bool, Error> {
    match row.get("owner_slot_released") {
        None => Ok(false),
        Some(Bson::Boolean(released)) => Ok(*released),
        Some(_) => Err(Error::InvalidRecord("sandboxes.owner_slot_released")),
    }
}

// formal: core — Decode the original lease and pass the observed status and evidence fields to the disposition rule. | store::account_erasure::guards::lease_rules::retirement_lease_disposition
pub(super) fn retirement_lease(row: &Document) -> Result<Option<ActiveOpLease>, Error> {
    use lease_rules::{ObservedOperation, RetirementEvidence};

    let lease = row
        .get("op_lease")
        .filter(|lease| **lease != Bson::Null)
        .map(|lease| mongodb::bson::deserialize_from_bson::<ActiveOpLease>(lease.clone()))
        .transpose()
        .map_err(|_| Error::InvalidRecord("sandbox operation lease"))?;
    let operation = lease.map(|lease| match lease.op_kind {
        MajorOpKind::RetireSandbox => ObservedOperation::Retirement(lease),
        _ => ObservedOperation::Other,
    });
    let retired = row.get_str("status").ok() == Some(SandboxStatus::Retired.as_str());
    let evidence = RetirementEvidence {
        seal: row.contains_key("retirement_seal"),
        debt_groups: row.contains_key("retirement_expected_debt_groups"),
        no_effect_proofs: row.contains_key("retirement_no_effect_proofs"),
        preemption: row.contains_key("retirement_preemption"),
    };
    lease_rules::retirement_lease_disposition(operation, retired, evidence)
        .map_err(|()| Error::InvalidRecord("retirement lease"))
}

pub(super) fn debt_error(error: WriterError) -> Error {
    match error {
        WriterError::Mongo(error) => error.into(),
        other => Error::Store(format!("outbox debt settlement: {other}")),
    }
}

/// Remove a bounded owner page only after every surviving debt still proves closure.
/// A transferred guard and its successor are deleted in the same transaction.
// formal: core — Use the checked terminal plan and report the exact count only after the driver confirms the commit. | MongoDB terminal operations | Abort a refusal in the same session and preserve any abort or commit error. | store::account_erasure::guards::settlement_rules::debt_removal_end
pub(super) async fn erase_debt_page(
    db: &Database,
    context: &Context,
) -> Result<Option<u64>, Error> {
    let mut session = db.client().start_session().await?;
    start_transaction(&mut session).await?;
    let result = erase_debt_page_in_session(db, &mut session, context).await;
    match settlement_rules::debt_removal_end(result) {
        settlement_rules::DebtRemovalEnd::Commit(count) => {
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(Some(count)),
                CommitOutcome::Retry(error)
                | CommitOutcome::Unknown(error)
                | CommitOutcome::Failed(error) => Err(error.into()),
            }
        }
        settlement_rules::DebtRemovalEnd::Abort(refused) => {
            session.abort_guarded().await?;
            refused
        }
    }
}

// formal: core — Require closure for the owner, direct debts and companion watches, then refuse while a parent exists. | MongoDB cursor, identity sets and transaction | Compare the live parent and all candidate debts in the same session and require the entire expected count. | store::account_erasure::guards::settlement_rules::confirm_debt_removal
async fn erase_debt_page_in_session(
    db: &Database,
    session: &mut ClientSession,
    context: &Context,
) -> Result<Option<u64>, Error> {
    let owner = SubjectId::new(context.subject.clone());
    let debts = OutboxDebtStore::new(db)
        .erasure_closed_for_owner(session, &owner)
        .await
        .map_err(debt_error)?;
    if !debts.is_closed() {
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
            "_id": 1, "sandbox_id": 1, "source_guard": 1, "late_mint_watch": 1,
            "retirement_successor.key": 1, "guard_resolution.successor_key": 1,
        })
        .hint(mongodb::options::Hint::Keys(doc! {"owner_id": 1, "_id": 1}))
        .sort(doc! {"_id": 1})
        // Each checked row has at most one companion, so the delete stays below 500 IDs.
        .limit(250)
        .session(&mut *session)
        .await?;
    let mut ids = BTreeSet::new();
    let mut verified_closed = BTreeSet::new();
    let mut parents = BTreeSet::new();
    while let Some(row) = cursor.next(&mut *session).await.transpose()? {
        if !OutboxDebtStore::watch_is_closed(&row) {
            return Ok(None);
        }
        let id = row
            .get_str("_id")
            .map_err(|_| Error::InvalidRecord(OUTBOX_DEBTS))?
            .to_owned();
        verified_closed.insert(id.clone());
        ids.insert(id);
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
    let linked_to_verify: Vec<_> = ids.difference(&verified_closed).cloned().collect();
    match settlement_rules::debt_page_after_read(ids.len(), linked_to_verify.len()) {
        settlement_rules::DebtPageAfterRead::Empty => return Ok(Some(0)),
        settlement_rules::DebtPageAfterRead::CheckParents => {}
        settlement_rules::DebtPageAfterRead::ReadLinked => {
            let mut linked_cursor = rows
                .find(doc! {"_id": {"$in": &linked_to_verify}})
                .projection(doc! {"_id": 1, "late_mint_watch": 1})
                .session(&mut *session)
                .await?;
            while let Some(carrier) = linked_cursor.next(&mut *session).await.transpose()? {
                if !OutboxDebtStore::watch_is_closed(&carrier) {
                    return Ok(None);
                }
            }
        }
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
    let watch_closed_predicate = OutboxDebtStore::watch_closed_delete_predicate();
    let deleted = rows
        .delete_many(doc! {"$and": [&scope, &watch_closed_predicate, &doc! {"_id": {"$in": &ids}}]})
        .session(session)
        .await?
        .deleted_count;
    Ok(settlement_rules::confirm_debt_removal(
        ids.len() as u64,
        deleted,
    ))
}

// formal: core — Project Sandbox status and decoded BSON instants to the joint gate. | store::account_erasure::guards::lease_rules::retired_work_blocks
fn sandbox_waits(sandbox: &layer2_core::sandbox::Sandbox, now: &str) -> bool {
    use mongodb::bson::DateTime;

    let now = DateTime::parse_rfc3339_str(now)
        .ok()
        .map(DateTime::timestamp_millis);
    let expiry = sandbox.work.lease.as_ref().map(|lease| {
        DateTime::parse_rfc3339_str(&lease.expires_at)
            .ok()
            .map(DateTime::timestamp_millis)
    });
    lease_rules::retired_work_blocks(sandbox.status == SandboxStatus::Retired, expiry, now)
}

// formal: core — Use the proved retirement state and exact claim requirement to choose the fenced delete clauses. | MongoDB | An empty clause set selects no ID. Both paths preserve the same retained parent and requested IDs. | store::account_erasure::guards::preflight_rules::sandbox_delete_filter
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
        let claim = preflight_rules::sandbox_delete_filter(
            sandbox_waits(&sandbox, now),
            context.sandbox_claim.as_ref(),
        );
        let filter = match claim {
            preflight_rules::SandboxDeleteFilter::Hold => continue,
            preflight_rules::SandboxDeleteFilter::RequireClaim(claim) => {
                let mut filter = retired_sandbox_fence(row, &sandbox)?;
                filter.insert(
                    super::sandbox_claims::FIELD,
                    super::sandbox_claims::exact(claim),
                );
                filter
            }
            preflight_rules::SandboxDeleteFilter::RequireUnclaimed => {
                super::sandbox_claims::without_claim(retired_sandbox_fence(row, &sandbox)?)
            }
        };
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
    if sandbox.status != SandboxStatus::Retired {
        return Err(Error::InvalidRecord("retired Sandbox status"));
    }
    retirement_sandbox_fence(row, sandbox)
}

// formal: blocked — MongoDB implements the BSON type and value comparison. | MongoDB server | The retained revision bounds use store::account_erasure::guards::lease_rules::retirement_parent_revision. The remaining fields must retain their BSON type and value. | store::account_erasure::sandbox_claim_tests::sandbox_claim_parent_delete_rejects_replacement_and_stale_operation
pub(super) fn retirement_sandbox_fence(
    row: &Document,
    sandbox: &layer2_core::sandbox::Sandbox,
) -> Result<Document, Error> {
    let (revision, record_revision) =
        lease_rules::retirement_parent_revision(row.get("revision"), sandbox.revision)
            .ok_or(Error::InvalidRecord("sandboxes"))?;
    let owner = Bson::from(sandbox.owner.as_str());
    let status = Bson::from(sandbox.status.as_str());
    let fields = vec![
        as_read("owner", Some(&owner)),
        as_read("revision", Some(revision)),
        as_read(
            "record.revision",
            super::context::value(row, "record.revision"),
        ),
        as_read("status", Some(&status)),
        as_read("record.status", Some(&status)),
        as_read(
            "record.work.lease",
            super::context::value(row, "record.work.lease"),
        ),
        as_read("op_lease", row.get("op_lease")),
    ];
    Ok(super::super::sandbox_quarantine::exclude(doc! {
        "_id": sandbox.id.as_str(),
        "record.revision": record_revision,
        "$expr": {"$and": fields},
    }))
}
/// This field is still what was read: the same content in the same BSON type, or still missing.
// formal: blocked — Compare a stored field with its read value by type and content. | MongoDB server | The server names both types, and only a missing field is compared as missing. | store::account_erasure::guards::rules_tests::a_read_field_is_fenced_by_its_type_and_its_content
pub(super) fn as_read(field: &str, read: Option<&Bson>) -> Document {
    let stored = format!("${field}");
    let Some(read) = read else {
        return doc! {"$eq":[{"$type":stored},"missing"]};
    };
    let read = doc! {"$literal":read};
    doc! {"$and":[{"$eq":[{"$type":&stored},{"$type":&read}]},{"$eq":[stored,read]}]}
}
/// The rows as they were read, for the fields that the hold and the owner depend on.
pub(super) fn billing_filter(rows: &[Document], ids: &[Bson]) -> Document {
    let clauses: Vec<_> = rows
        .iter()
        .filter(|row| row.get("_id").is_some_and(|id| ids.contains(id)))
        .map(|row| {
            let fields = [
                "revision", "pending", "windows", "current", "stopped", "owner_id",
            ]
            .map(|field| as_read(field, row.get(field)));
            doc! {"_id":row.get("_id").unwrap().clone(),"$expr":{"$and":fields.to_vec()}}
        })
        .collect();
    doc! {"_id":{"$in":ids},"$or":clauses}
}

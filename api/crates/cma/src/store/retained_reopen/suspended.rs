//! One-time suspended recovery settlement and predecessor exclusion.
use crate::store::agent_log_segments::transaction_scope::{CreditScope, StoreScope};
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_core_store::credit_standing::CreditPreflight;
use futures_util::future::BoxFuture;
use layer2_core::{
    sandbox::{
        apply_suspended_reopen,
        lifecycle::{ActiveOpLease, MajorOpKind},
        store::SandboxRuntimeLossRequest,
        RetainedReopenReplay, RetainedSuspendedReopenReceipt, RetainedSuspendedReopenRequest,
        Sandbox, SandboxEvent, SandboxInterruptionCause, SandboxStatus,
    },
    sandbox_shard_id, seconds_from_rfc3339, DeterministicKeyTree,
};
use mongodb::bson::{Bson, Document};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::*;
use crate::store::{
    sandbox_controls::atomic_pause_revive::{
        retained_command_epoch, retained_revive_fields, RETAINED_OPERATION_RESET_FIELDS,
    },
    sandbox_events::{append_with_receipt, reconcile_event_with_snapshot_session},
    sandbox_mongo::{record_bson, signed, DOCUMENT_SCHEMA_VERSION},
    sandbox_reconciliation::settle_reopen_agents,
    sandbox_usage::save::record_saved,
    sandboxes::read_sandbox,
};

pub(super) use cma_core_store::sandbox_storage::reopen_history::SUSPENDED_FIELD;

use cma_core_store::sandbox_storage::reopen_futures::box_retained_reopen;
#[cfg(test)]
#[path = "suspended_tests.rs"]
mod tests;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Exclusion {
    kind: String,
    version: u32,
    receipt_sha256: String,
}

fn corrupt() -> SandboxStoreError {
    SandboxStoreError::Corrupt("suspended retained opening receipt is invalid".into())
}

pub(super) fn require_personal(
    policy: Option<&Document>,
    parent: &Sandbox,
) -> Result<(), SandboxStoreError> {
    if let Some(policy) = policy {
        let personal = crate::store::resource_access::read_inventory_policy(policy)
            .and_then(|policy| policy.personal_owner_of(parent))
            .map_err(|_| {
                SandboxStoreError::Corrupt("invalid retained recovery ownership".into())
            })?;
        if !personal {
            return Err(SandboxStoreError::NotFound);
        }
    }
    Ok(())
}

fn receipt_digest(receipt: &RetainedSuspendedReopenReceipt) -> Result<String, SandboxStoreError> {
    let bytes = serde_json::to_vec(receipt).map_err(|_| corrupt())?;
    let mut hash = Sha256::new();
    hash.update(b"cma.retained-suspended-reopen.receipt.v2\0");
    hash.update(bytes);
    Ok(format!("{:x}", hash.finalize()))
}

pub(super) fn pair(
    row: &Document,
) -> Result<Option<RetainedSuspendedReopenReceipt>, SandboxStoreError> {
    let Some(value) = row.get(SUSPENDED_FIELD) else {
        // A lone exclusion is unreadable as v1 and must also fail closed here.
        transaction::read_receipt(row)?;
        return Ok(None);
    };
    let receipt: RetainedSuspendedReopenReceipt =
        mongodb::bson::deserialize_from_bson(value.clone()).map_err(|_| corrupt())?;
    let marker: Exclusion =
        mongodb::bson::deserialize_from_bson(row.get(FIELD).cloned().ok_or_else(corrupt)?)
            .map_err(|_| corrupt())?;
    if marker.kind != "suspended_native_reopen"
        || marker.version != 2
        || marker.receipt_sha256 != receipt_digest(&receipt)?
    {
        return Err(corrupt());
    }
    let parent = read_sandbox(row)?;
    let last_seq =
        u64::try_from(row.get_i64("last_seq").map_err(|_| corrupt())?).map_err(|_| corrupt())?;
    validate_receipt(&receipt, &parent, last_seq)?;
    Ok(Some(receipt))
}

pub(super) fn validate_receipt(
    receipt: &RetainedSuspendedReopenReceipt,
    parent: &Sandbox,
    last_seq: u64,
) -> Result<(), SandboxStoreError> {
    let accepted = &receipt.accepted;
    if receipt.version != 2
        || receipt.sandbox_id != parent.id
        || receipt.owner != parent.owner
        || receipt.expected_revision == 0
        || receipt.expected_revision.checked_add(1) != Some(accepted.revision)
        || accepted.revision > parent.revision
        || receipt.event_seq == 0
        || receipt.event_seq > last_seq
        || receipt.authority_generation == 0
        || seconds_from_rfc3339(&accepted.accepted_at).is_none()
        || (accepted.revision == parent.revision && accepted.accepted_at != parent.updated_at)
        || [
            receipt.key_sha256.as_str(),
            receipt.snapshot_sha256.as_str(),
            receipt.settled_sha256.as_str(),
        ]
        .iter()
        .any(|hash| {
            hash.len() != 64
                || !hash
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
        || !matches_reopen_authority(receipt, parent)
    {
        return Err(corrupt());
    }
    Ok(())
}

fn matches_reopen_authority(receipt: &RetainedSuspendedReopenReceipt, parent: &Sandbox) -> bool {
    let accepted = &receipt.accepted;
    let original_fence = receipt.authority_generation;
    if accepted.operation_id.starts_with("sandbox-lifecycle-v1:") {
        return accepted.operation_id
            == format!("sandbox-lifecycle-v1:{}:{original_fence}", parent.id)
            && original_fence < parent.lifecycle.next_authority
            && parent.operation_lease().is_none_or(|lease| {
                lease.op_id != accepted.operation_id || lease.op_kind == MajorOpKind::ReviveSandbox
            });
    }
    accepted.operation_id
        == operation_id(
            parent,
            receipt.expected_revision,
            &receipt.key_sha256,
            original_fence,
        )
        && parent.operation_lease().is_some_and(|lease| {
            if lease.op_id == accepted.operation_id {
                lease.op_kind == MajorOpKind::ReviveSandbox
                    && lease.originating_fence() == original_fence
            } else {
                accepted.revision < parent.revision && lease.originating_fence() > original_fence
            }
        })
}

fn operation_id(parent: &Sandbox, revision: u64, key_sha256: &str, fence: u64) -> String {
    DeterministicKeyTree::ingress_scope_key(
        parent.owner.as_str(),
        "suspended-retained-reopen",
        &format!("{}:{revision}:{key_sha256}:{fence}", parent.id),
    )
}

pub(in crate::store) async fn replay(
    store: &MongoSandboxStore,
    id: &SandboxId,
) -> Result<Option<RetainedReopenReplay>, SandboxStoreError> {
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .await
        .map_err(unavailable)?;
    let row = store
        .sandboxes
        .find_one(doc! {"_id":id.as_str()})
        .read_concern(ReadConcern::snapshot())
        .session(&mut session)
        .await
        .map_err(unavailable)?
        .ok_or(SandboxStoreError::NotFound)?;
    if row.contains_key(SUSPENDED_FIELD) {
        let policy = store
            .resource_policies
            .find_one(doc! {"_id":id.as_str()})
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .await
            .map_err(unavailable)?;
        require_personal(policy.as_ref(), &read_sandbox(&row)?)?;
        return Ok(pair(&row)?.map(Into::into));
    }
    history::read_original(store, &row, &mut session, Some(ReadConcern::snapshot()))
        .await
        .map(|receipt| receipt.map(Into::into))
        .map_err(ApplyError::domain)
}

enum Applied {
    Replay(RetainedReopenAccepted),
    Commit(Box<RetainedSuspendedReopenReceipt>, SandboxEvent, bool),
}

pub(in crate::store) async fn admit_suspended(
    store: &MongoSandboxStore,
    request: RetainedSuspendedReopenRequest,
) -> Result<RetainedReopenAccepted, SandboxStoreError> {
    request.proof.validate(&request.snapshot)?;
    let credit = store
        .fresh_runtime_credit(&request.snapshot.retained.sandbox.owner)
        .await
        .ok()
        .flatten();
    for _ in 0..TRANSACTION_ATTEMPTS {
        // A replay can use its committed receipt even if the admission clock is unavailable.
        let admitted_at = store.sandbox_phases("failed").server_time_ms().await;
        let mut session = store.client.start_session().await.map_err(unavailable)?;
        let scope = match TransactionScope::start(&mut session).await {
            Ok(scope) => scope,
            Err(error) if is_transient(&error) => continue,
            Err(error) => return Err(unavailable(error)),
        };
        let (receipt, event, repeat) =
            match apply(store, &request, admitted_at, credit.as_ref(), scope).await {
                Ok(Applied::Commit(receipt, event, repeat)) => (receipt, event, repeat),
                Ok(Applied::Replay(accepted)) => {
                    let _ = session.abort_guarded().await;
                    return Ok(accepted);
                }
                Err(ApplyError::Driver(error)) if is_transient(&error) => {
                    let _ = session.abort_guarded().await;
                    continue;
                }
                Err(error) => {
                    let _ = session.abort_guarded().await;
                    return Err(error.domain());
                }
            };
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => return Ok(receipt.accepted),
            CommitOutcome::Retry(_) => continue,
            CommitOutcome::Unknown(error) => {
                let time = session.operation_time().ok_or_else(|| unavailable(error))?;
                let store = store.clone();
                return wait_for_reconciliation(
                    "suspended retained reopening commit",
                    async move {
                        reconcile(&store, &receipt, &event, time, repeat).await?;
                        Ok(receipt.accepted)
                    },
                )
                .await
                .map_err(unavailable)?;
            }
            CommitOutcome::Failed(error) => return Err(unavailable(error)),
        }
    }
    Err(unavailable(
        "suspended retained reopening transaction retries exhausted",
    ))
}

/// The admission transaction body, built before the retry loop polls it.
fn apply<'a, 's: 'a>(
    store: &'a MongoSandboxStore,
    request: &'a RetainedSuspendedReopenRequest,
    admitted_at: Result<i64, SandboxStoreError>,
    credit: Option<&'a CreditPreflight>,
    scope: TransactionScope<'s>,
) -> BoxFuture<'a, Result<Applied, ApplyError>> {
    box_retained_reopen(|| apply_transaction(store, request, admitted_at, credit, scope))
}

async fn apply_transaction(
    store: &MongoSandboxStore,
    request: &RetainedSuspendedReopenRequest,
    admitted_at: Result<i64, SandboxStoreError>,
    credit: Option<&CreditPreflight>,
    mut scope: TransactionScope<'_>,
) -> Result<Applied, ApplyError> {
    let parent = &request.snapshot.retained.sandbox;
    let row = scope
        .find_one(&store.sandboxes, doc! {"_id":parent.id.as_str()})
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
    let durable = read_sandbox(&row).map_err(ApplyError::Domain)?;
    if durable.owner != parent.owner {
        return Err(ApplyError::Domain(SandboxStoreError::NotFound));
    }
    let previous = scope
        .retained_reopen_history(store, &row, &request.key_sha256)
        .await?;
    if let Some(receipt) = previous.replay {
        if receipt.expected_revision != parent.revision {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        return Ok(Applied::Replay(receipt.accepted));
    }
    let repeat = previous.latest_revision.is_some();
    if previous.latest_revision.is_some_and(|latest| {
        !request.repeat_authorized
            || durable.status != SandboxStatus::Failed
            || durable.revision <= latest
    }) || durable.revision != parent.revision
        || durable.operation_lease() != parent.operation_lease()
    {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    scope
        .check_fresh_runtime_credit(store, &durable, credit)
        .await
        .map_err(ApplyError::Driver)?
        .map_err(ApplyError::Domain)?;
    let (current, last_seq) = {
        let view_scope = &mut scope;
        let id = &parent.id;
        box_retained_reopen(move || {
            view_scope.retained_reopen_view(
                store,
                id,
                RetainedReopenPath::Suspended,
                IntegrityFailurePolicy::Quarantine,
            )
        })
    }
    .await?;
    let lease = propose_lease(
        store,
        &durable,
        &request.key_sha256,
        admitted_at.map_err(ApplyError::Domain)?,
    )?;
    let (settlement, receipt) =
        apply_suspended_reopen(&current, request, lease.clone()).map_err(ApplyError::Domain)?;
    let loss = SandboxRuntimeLossRequest {
        sandbox_id: parent.id.clone(),
        expected_revision: parent.revision,
        expected_lease: parent.operation_lease().cloned(),
        expected_runtime: parent.runtime.clone(),
        retain_runtime: true,
        interruption_cause: SandboxInterruptionCause::RuntimeUnavailable,
        observed_at: request.requested_at.clone(),
        // A suspended reopen is not a native retirement.
        native_retirement_finality: false,
    };
    let session = settle_reopen_agents(
        store,
        parent,
        &current.retained.agents,
        &settlement.agents,
        &loss,
        scope,
    )
    .await?;
    transaction::fence_membership(store, &current, session).await?;
    let next_generation = settlement.sandbox.lifecycle.runtime_generation_high_water;
    match row.get("runtime_generation") {
        None | Some(Bson::Null) => {}
        Some(Bson::Int32(v)) if u64::try_from(*v).is_ok_and(|g| g < next_generation) => {}
        Some(Bson::Int64(v)) if u64::try_from(*v).is_ok_and(|g| g < next_generation) => {}
        _ => return Err(ApplyError::Domain(SandboxStoreError::Conflict)),
    }
    let epoch = retained_command_epoch(&row).map_err(admission_error)?;
    let mut next = retained_revive_fields(&row, &durable, &settlement.sandbox, &lease, epoch)
        .map_err(admission_error)?;
    next.insert(
        "op_lease",
        record_bson(&lease).map_err(|_| ApplyError::Domain(corrupt()))?,
    );
    let number = |value| {
        signed(value, "suspended reopening fence")
            .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))
    };
    let mut filter = doc! {
        "_id": parent.id.as_str(), "owner": parent.owner.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION, "revision": number(parent.revision)?,
        "status": "failed", "last_seq": number(last_seq)?,
        "owner_epoch": row.get("owner_epoch").cloned().unwrap_or(Bson::Null),
        "runtime_generation": row.get("runtime_generation").cloned().unwrap_or(Bson::Null),
        "op_lease": match row.get("op_lease") {
            Some(Bson::Null) => Bson::Document(doc! { "$type": "null" }),
            Some(lease) => lease.clone(),
            None => Bson::Document(doc! { "$exists": false }),
        },
        "$expr": { "$lt": [{ "$toLong": "$$NOW" }, lease.lease_until_ms] },
        "channel_reuse_cleanup_execution": { "$exists": false }, "channel_retirement_finalization": { "$exists": false },
    };
    let event_receipt = if repeat {
        Some(
            history::Receipt::Suspended(receipt.clone())
                .document(receipt.event_seq)
                .map_err(ApplyError::Domain)?,
        )
    } else {
        let marker = Exclusion {
            kind: "suspended_native_reopen".into(),
            version: 2,
            receipt_sha256: receipt_digest(&receipt).map_err(ApplyError::Domain)?,
        };
        let encode = |msg| move |_| domain(msg);
        next.extend(doc! {
            FIELD: record_bson(&marker).map_err(encode("suspended reopening marker cannot be encoded"))?,
            SUSPENDED_FIELD: record_bson(&receipt).map_err(encode("suspended reopening receipt cannot be encoded"))?,
        });
        filter.extend(doc! { FIELD: { "$exists": false }, SUSPENDED_FIELD: { "$exists": false } });
        None
    };
    let mut change = crate::store::work_lease_update::replacement(next);
    change.push(doc! { "$unset": RETAINED_OPERATION_RESET_FIELDS.to_vec() });
    let written = store
        .sandboxes
        .update_one(crate::store::work_schema::query(filter), change)
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    if written.matched_count != 1 {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    record_saved(store, session, &settlement.sandbox, parent.revision).await?;
    let [kind] = settlement
        .events
        .try_into()
        .map_err(|_| domain("suspended reopening event is invalid"))?;
    let event = append_with_receipt(
        store,
        session,
        &parent.id,
        request.requested_at.clone(),
        kind,
        event_receipt,
    )
    .await?;
    if event.seq != receipt.event_seq {
        return Err(ApplyError::Domain(SandboxStoreError::SequenceConflict));
    }
    Ok(Applied::Commit(Box::new(receipt), event, repeat))
}

fn admission_error(error: crate::store::sandbox_transactions::ApplyError) -> ApplyError {
    match error {
        crate::store::sandbox_transactions::ApplyError::Domain(error) => ApplyError::Domain(error),
        crate::store::sandbox_transactions::ApplyError::Driver(error) => ApplyError::Driver(error),
    }
}

fn propose_lease(
    store: &MongoSandboxStore,
    parent: &Sandbox,
    key_sha256: &str,
    now: i64,
) -> Result<ActiveOpLease, ApplyError> {
    let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
    let shard = sandbox_shard_id(parent.id.as_str());
    let member = store
        .sandbox_admission_routing()
        .and_then(|routing| routing.snapshot(tokio::time::Instant::now()))
        .and_then(|view| {
            view.owner_of(shard)
                .map(|member| member.instance_id.clone())
        })
        .ok_or_else(|| {
            ApplyError::Domain(unavailable("suspended reopening placement unavailable"))
        })?;
    let predecessor = parent.operation_lease();
    let fence = predecessor
        .map_or(0, |lease| lease.op_fence)
        .checked_add(1)
        .ok_or_else(conflict)?;
    ActiveOpLease::successor(
        predecessor,
        operation_id(parent, parent.revision, key_sha256, fence),
        MajorOpKind::ReviveSandbox,
        member,
        now,
    )
    .ok_or_else(conflict)
}

async fn reconcile(
    store: &MongoSandboxStore,
    receipt: &RetainedSuspendedReopenReceipt,
    event: &SandboxEvent,
    time: mongodb::bson::Timestamp,
    repeat: bool,
) -> Result<(), SandboxStoreError> {
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .snapshot_time(time)
        .await
        .map_err(unavailable)?;
    let row = store
        .sandboxes
        .find_one(doc! {"_id":receipt.sandbox_id.as_str()})
        .read_concern(ReadConcern::snapshot())
        .session(&mut session)
        .await
        .map_err(unavailable)?
        .ok_or_else(|| unavailable("suspended reopening receipt is unresolved"))?;
    let receipt_matches = if repeat {
        history::matches_event_receipt(
            store,
            event,
            history::Receipt::Suspended(receipt.clone()),
            &mut session,
        )
        .await?
    } else {
        pair(&row)?.as_ref() == Some(receipt)
    };
    if !receipt_matches
        || reconcile_event_with_snapshot_session(store, event, &mut session)
            .await?
            .is_none()
    {
        return Err(unavailable(
            "suspended reopening receipt pair or event is unresolved",
        ));
    }
    Ok(())
}

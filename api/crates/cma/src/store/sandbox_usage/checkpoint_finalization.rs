//! Retired homes stay visible to the meter until final release evidence.
use super::checkpoint::{UsageCheckpointAuthority, UsageCheckpointOutcome};
use super::checkpoint_lease::CheckpointLease;
use super::checkpoint_schema::{AUDIT, PENDING_INDEX};
use super::*;
use futures_util::TryStreamExt;
use mongodb::{options::Hint, Collection};

const PAGE: i64 = 100;
const CURSOR_ID: &str = "terminal-audit-v1";

fn unavailable(_: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable("usage finalization recovery unavailable".into())
}

fn audit(store: &MongoSandboxStore) -> Collection<Document> {
    crate::store::durability::majority_collection(
        &store.client.database(&store.sandboxes.namespace().db),
        AUDIT,
    )
}

/// Read legacy retained storage evidence without admitting a lifecycle
/// operation. Today's aggregate rejects retired, unreleased homes.
pub(super) fn read_terminal(document: &Document) -> Result<(Sandbox, bool), SandboxStoreError> {
    if let Ok(sandbox) = crate::store::sandboxes::read_sandbox(document) {
        return Ok((sandbox, false));
    }
    let authority = UsageCheckpointAuthority::read(document)?;
    let sandbox: Sandbox =
        crate::store::work_schema::read(document).map_err(SandboxStoreError::Corrupt)?;
    let invalid = || SandboxStoreError::Corrupt("unresolved terminal storage evidence".into());
    if crate::store::sandbox_quarantine::contains(document)
        || authority.status != "retired"
        || sandbox.status.as_str() != "retired"
        || sandbox.id.as_str() != authority.sandbox_id
        || sandbox.owner.as_str() != document.get_str("owner").map_err(|_| invalid())?
        || i64::try_from(sandbox.revision).ok() != Some(authority.revision)
        || sandbox.runtime.is_some()
        || document
            .get("runtime_version")
            .is_some_and(|value| value != &mongodb::bson::Bson::Null)
    {
        return Err(invalid());
    }
    let home = sandbox
        .lifecycle
        .home
        .as_ref()
        .filter(|home| !home.released && home.receipt.is_some())
        .ok_or_else(invalid)?;
    home.validate(&sandbox.id).map_err(|_| invalid())?;
    // A typed, intact receipt is the allocation witness. This snapshot is
    // used only by the terminal usage meter and never persisted as a Sandbox.
    Ok((sandbox, true))
}

fn unresolved(state: Option<&SandboxUsage>, authority: &UsageCheckpointAuthority) -> bool {
    state.is_none_or(|state| {
        state.status != "retired"
            || i64::try_from(state.source_revision).ok() != Some(authority.revision)
            || i64::try_from(state.source_seq).ok() != Some(authority.source_seq)
            || !state.complete_lifecycle
    })
}

pub(super) async fn retain_unresolved(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    authority: &UsageCheckpointAuthority,
    legacy: bool,
) -> Result<(), TransactionEventError> {
    let state = store
        .sandbox_usage
        .find_one(doc! {"_id":&authority.sandbox_id})
        .session(&mut *session)
        .await
        .map_err(TransactionEventError::Driver)?
        .as_ref()
        .map(read_state)
        .transpose()
        .map_err(TransactionEventError::Domain)?;
    if let Some(state) = state
        .as_ref()
        .filter(|state| state.status == "retired" && state.allocation.disk_gib > 0)
    {
        store.sandbox_usage.update_one(
            doc! {"_id":&authority.sandbox_id,"revision":signed(state.revision,"usage revision")
                .map_err(|error| TransactionEventError::Domain(SandboxStoreError::Corrupt(error)))?},
            doc! {"$set":{"usage_finalization_pending":true}},
        ).session(&mut *session).await.map_err(TransactionEventError::Driver)?;
    }
    if legacy || unresolved(state.as_ref(), authority) {
        let result = audit(store)
            .update_one(
                doc! {"_id":format!("hold:{}",authority.sandbox_id)},
                doc! {"$setOnInsert":{
                    "kind":"missing_finalization_evidence",
                    "sandbox_id":&authority.sandbox_id,
                }},
            )
            .upsert(true)
            .session(&mut *session)
            .await
            .map_err(TransactionEventError::Driver)?;
        if result.upserted_id.is_some() {
            tracing::warn!("retained usage finalization evidence requires reconciliation");
        }
    }
    Ok(())
}

async fn recover_one(
    store: &MongoSandboxStore,
    authority: &UsageCheckpointAuthority,
    holder: &str,
) -> Result<bool, SandboxStoreError> {
    if authority.status != "retired" {
        return Ok(false);
    }
    let Some(lease) = CheckpointLease::claim(store, &authority.sandbox_id, holder, 300).await?
    else {
        return Ok(false);
    };
    match store.checkpoint_claimed(authority, &lease, 300).await {
        Ok(outcome) => Ok(outcome != UsageCheckpointOutcome::Superseded),
        Err(SandboxStoreError::Conflict) => Ok(false),
        Err(error) => Err(error),
    }
}

async fn hold_corrupt(store: &MongoSandboxStore, id: &str) -> Result<(), SandboxStoreError> {
    let result = audit(store)
        .update_one(
            doc! {"_id":format!("hold:{id}")},
            doc! {"$setOnInsert":{"kind":"unresolved_terminal_evidence","sandbox_id":id}},
        )
        .upsert(true)
        .await
        .map_err(unavailable)?;
    if result.upserted_id.is_some() {
        tracing::warn!("terminal audit retains unresolved usage evidence");
    }
    Ok(())
}

async fn recover_pending(
    store: &MongoSandboxStore,
    id: &str,
    holder: &str,
) -> Result<(), SandboxStoreError> {
    let Some(parent) = store
        .sandboxes
        .find_one(doc! {"_id":id})
        .projection(UsageCheckpointAuthority::projection())
        .await
        .map_err(unavailable)?
    else {
        return hold_corrupt(store, id).await;
    };
    let result = async {
        let authority = UsageCheckpointAuthority::read(&parent)?;
        recover_one(store, &authority, holder).await
    }
    .await;
    match result {
        Ok(_) => Ok(()),
        Err(SandboxStoreError::Corrupt(_)) => hold_corrupt(store, id).await,
        Err(error) => Err(error),
    }
}

pub(super) async fn recover(
    store: &MongoSandboxStore,
    holder: &str,
) -> Result<(), SandboxStoreError> {
    let mut after = String::new();
    loop {
        let rows = store
            .sandbox_usage
            .find(doc! {"usage_finalization_pending":true,"_id":{"$gt":&after}})
            .hint(Hint::Name(PENDING_INDEX.into()))
            .sort(doc! {"_id":1})
            .projection(doc! {"_id":1})
            .limit(PAGE)
            .await
            .map_err(unavailable)?
            .try_collect::<Vec<_>>()
            .await
            .map_err(unavailable)?;
        for row in &rows {
            after = row
                .get_str("_id")
                .map_err(|_| {
                    SandboxStoreError::Corrupt("invalid usage finalization identity".into())
                })?
                .into();
            recover_pending(store, &after, holder).await?;
        }
        if rows.len() < PAGE as usize {
            break;
        }
        tokio::task::yield_now().await;
    }
    audit_page(store, holder).await
}

async fn audit_page(store: &MongoSandboxStore, holder: &str) -> Result<(), SandboxStoreError> {
    let progress = audit(store);
    progress
        .update_one(
            doc! {"_id":CURSOR_ID},
            doc! {"$setOnInsert":{"after":"","complete":false}},
        )
        .upsert(true)
        .await
        .map_err(unavailable)?;
    let row = progress
        .find_one(doc! {"_id":CURSOR_ID})
        .await
        .map_err(unavailable)?
        .ok_or(SandboxStoreError::Conflict)?;
    if row
        .get_bool("complete")
        .map_err(|_| SandboxStoreError::Corrupt("invalid terminal usage audit progress".into()))?
    {
        return Ok(());
    }
    let start = row
        .get_str("after")
        .map_err(|_| SandboxStoreError::Corrupt("invalid terminal usage audit cursor".into()))?;
    let rows = store
        .sandboxes
        .find(doc! {"status":"retired","_id":{"$gt":start}})
        .hint(Hint::Name("sandboxes_maintenance_page".into()))
        .sort(doc! {"_id":1})
        .limit(PAGE)
        .await
        .map_err(unavailable)?
        .try_collect::<Vec<_>>()
        .await
        .map_err(unavailable)?;
    let mut after = start.to_owned();
    for row in &rows {
        let id = row
            .get_str("_id")
            .map_err(|_| SandboxStoreError::Corrupt("invalid terminal audit identity".into()))?;
        match audit_candidate(store, row, holder).await {
            Ok(true) => {}
            // Another replica may hold a valid lease. Keep the cursor here so
            // the next pass can establish evidence before moving on.
            Ok(false) | Err(SandboxStoreError::Conflict) => break,
            Err(SandboxStoreError::Corrupt(_)) => hold_corrupt(store, id).await?,
            Err(error) => return Err(error),
        }
        after = id.into();
    }
    let complete = rows.len() < PAGE as usize
        && rows
            .last()
            .is_none_or(|row| row.get_str("_id").ok() == Some(after.as_str()));
    progress
        .update_one(
            doc! {"_id":CURSOR_ID,"after":start,"complete":false},
            doc! {"$set":{"after":after,"complete":complete}},
        )
        .await
        .map_err(unavailable)?;
    Ok(())
}

async fn audit_candidate(
    store: &MongoSandboxStore,
    row: &Document,
    holder: &str,
) -> Result<bool, SandboxStoreError> {
    let authority = UsageCheckpointAuthority::read(row)?;
    let state_row = store
        .sandbox_usage
        .find_one(doc! {"_id":&authority.sandbox_id})
        .await
        .map_err(unavailable)?;
    let state = state_row.as_ref().map(read_state).transpose()?;
    let (sandbox, legacy) = read_terminal(row)?;
    let retained = layer2_core::sandbox_usage::Allocation::from_sandbox(&sandbox).disk_gib > 0;
    let pending = state_row
        .as_ref()
        .is_some_and(|row| row.get_bool("usage_finalization_pending").ok() == Some(true));
    let held = if legacy || unresolved(state.as_ref(), &authority) {
        audit(store)
            .find_one(doc! {"_id":format!("hold:{}",authority.sandbox_id)})
            .projection(doc! {"_id":1})
            .await
            .map_err(unavailable)?
            .is_some()
    } else {
        true
    };
    if (!pending && retained) || !held {
        if row.contains_key(crate::store::account_erasure::sandbox_claims::FIELD) {
            // An erasure operation owns this parent. Persist a hold before
            // advancing so the audit never waits on an unrelated owner.
            hold_corrupt(store, &authority.sandbox_id).await?;
            return Ok(true);
        }
        return recover_one(store, &authority, holder).await;
    }
    Ok(true)
}

//! Whole-Agent sequence-domain proof, independent of lifetime source length.
use super::capture::preview_budget::PreviewBudget;
use super::{corrupt, Head};
use crate::store::{
    agent_log_integrity::TransactionLogError,
    durability::majority_collection,
    migrations::agent_log_source_keys,
    sandbox_mongo::MongoSandboxStore,
    task_audit::{measure_evidence_read, EvidenceRead},
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{doc, Document},
    error::ErrorKind,
    options::{Collation, Hint, ReadConcern},
    ClientSession, Database,
};
use std::sync::atomic::Ordering;
use std::time::Duration;

pub(in crate::store) async fn require_index(
    database: &Database,
    budget: Option<&mut PreviewBudget>,
) -> Result<(), TransactionLogError> {
    // Catalog qualification is outside the data snapshot, as for the opening index.
    let inspection = agent_log_source_keys::inspect(database);
    let pending = match budget {
        Some(budget) => budget.catalog(inspection).await?,
        None => inspection.await,
    }
    .map_err(|reason| SandboxStoreError::Unavailable(reason.into()))?;
    if !pending.is_empty() {
        return Err(SandboxStoreError::Unavailable(
            "Agent log source-key index migration is required".into(),
        )
        .into());
    }
    Ok(())
}

pub(in crate::store) async fn require_index_cached(
    store: &MongoSandboxStore,
    budget: Option<&mut PreviewBudget>,
) -> Result<(), TransactionLogError> {
    if store.source_keys_index_verified.load(Ordering::Acquire) {
        return Ok(());
    }
    let database = store.client.database(&store.agent_log.namespace().db);
    require_index(&database, budget).await?;
    store
        .source_keys_index_verified
        .store(true, Ordering::Release);
    Ok(())
}

pub(super) async fn prove(
    database: &Database,
    head: &Head,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<(), TransactionLogError> {
    prove_budgeted(database, head, session, snapshot, None).await
}

pub(super) async fn prove_budgeted(
    database: &Database,
    head: &Head,
    session: &mut ClientSession,
    snapshot: bool,
    budget: Option<&mut PreviewBudget>,
) -> Result<(), TransactionLogError> {
    prove_inner(database, None, head, session, snapshot, budget, None).await
}

pub(super) async fn prove_for_store(
    store: &MongoSandboxStore,
    head: &Head,
    session: &mut ClientSession,
    snapshot: bool,
    budget: Option<&mut PreviewBudget>,
    prefetched_outside: Option<bool>,
) -> Result<(), TransactionLogError> {
    let database = store.client.database(&store.agent_log.namespace().db);
    prove_inner(
        &database,
        Some(store),
        head,
        session,
        snapshot,
        budget,
        prefetched_outside,
    )
    .await
}

async fn prove_inner(
    database: &Database,
    store: Option<&MongoSandboxStore>,
    head: &Head,
    session: &mut ClientSession,
    snapshot: bool,
    mut budget: Option<&mut PreviewBudget>,
    prefetched_outside: Option<bool>,
) -> Result<(), TransactionLogError> {
    let used_cache = match store {
        Some(store) => {
            let cached = store.source_keys_index_verified.load(Ordering::Acquire);
            if !cached {
                require_index_cached(store, budget.as_deref_mut()).await?;
            }
            cached
        }
        None => {
            require_index(database, budget.as_deref_mut()).await?;
            false
        }
    };
    // Both source queries join the caller's original data snapshot.
    let source = majority_collection::<Document>(database, "agent_log");
    // Under simple binary collation, [id, id + NUL) contains exactly id,
    // including arbitrary UTF-8 and embedded NUL. A hint alone can scan every
    // foreign malformed key when Mongo cannot infer the partial predicate.
    let malformed = source
        .find_one(doc! {"agent_id":&head.agent_id})
        .hint(Hint::Name(agent_log_source_keys::INDEX.into()))
        .min(doc! {"agent_id":&head.agent_id})
        .max(doc! {"agent_id":format!("{}\0", head.agent_id)})
        .collation(Collation::builder().locale("simple").build())
        .projection(doc! {"_id":0,"found":{"$literal":true}})
        .max_time(Duration::from_secs(5));
    let malformed = if snapshot {
        malformed.read_concern(ReadConcern::snapshot())
    } else {
        malformed
    };
    let malformed = match measure_evidence_read(
        EvidenceRead::SegmentedPoint,
        malformed.session(&mut *session),
    )
    .await
    {
        Ok(row) => row,
        Err(error) => {
            if used_cache && matches!(error.kind.as_ref(), ErrorKind::Command(_)) {
                if let Some(store) = store {
                    store
                        .source_keys_index_verified
                        .store(false, Ordering::Release);
                }
                require_index(database, budget.as_deref_mut()).await?;
            }
            return Err(TransactionLogError::Driver(error));
        }
    };
    if let Some(budget) = budget.as_deref_mut() {
        match &malformed {
            Some(row) => budget.charge_document(row)?,
            None => budget.charge(5)?,
        }
    }
    if malformed.is_some() {
        return Err(corrupt().into());
    }
    if let Some(found_outside) = prefetched_outside {
        if found_outside {
            return Err(SandboxStoreError::SequenceConflict.into());
        }
        return Ok(());
    }
    let outside = source
        .find_one(doc! {"agent_id":&head.agent_id,"$or":[
            {"seq":{"$lt":1_i64}},{"seq":{"$gt":head.last_seq}},
        ]})
        .hint(Hint::Name("agent_log_sequence".into()))
        .collation(Collation::builder().locale("simple").build())
        .projection(doc! {"_id":0,"found":{"$literal":true}})
        .max_time(Duration::from_secs(5));
    let outside = if snapshot {
        outside.read_concern(ReadConcern::snapshot())
    } else {
        outside
    };
    let outside = measure_evidence_read(EvidenceRead::SegmentedPoint, outside.session(session))
        .await
        .map_err(TransactionLogError::Driver)?;
    if let Some(budget) = budget {
        match &outside {
            Some(row) => budget.charge_document(row)?,
            None => budget.charge(5)?,
        }
    }
    if outside.is_some() {
        return Err(SandboxStoreError::SequenceConflict.into());
    }
    Ok(())
}

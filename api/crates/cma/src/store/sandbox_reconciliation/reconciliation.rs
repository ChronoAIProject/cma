use futures_util::TryStreamExt;
use layer2_core::sandbox::store::{Page, PageRequest, SandboxStoreError, MAX_PAGE_SIZE};
use layer2_core::sandbox::Sandbox;
use mongodb::bson::{doc, Timestamp};
use mongodb::options::ReadConcern;

use super::super::agent_log::read_entry;
use super::super::agents::read_agent;
use super::super::sandbox_events::reconcile_event_with_snapshot_session;
use super::super::sandbox_mongo::{signed, MongoSandboxStore};
use super::super::sandboxes::read_sandbox;
use super::transaction::RecoveryReceipt;

pub(super) async fn reconcile(
    store: &MongoSandboxStore,
    receipt: &RecoveryReceipt,
    snapshot_time: Timestamp,
) -> Result<bool, SandboxStoreError> {
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .snapshot_time(snapshot_time)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    let sandbox = store
        .sandboxes
        .find_one(doc! { "_id": receipt.sandbox.id.as_str() })
        .read_concern(ReadConcern::snapshot())
        .session(&mut session)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        .as_ref()
        .map(read_sandbox)
        .transpose()?;
    if !crate::store::work_lease_update::sandbox_matches(sandbox.as_ref(), &receipt.sandbox) {
        return Ok(false);
    }
    for recorded in &receipt.segmented {
        let original_logs = receipt
            .logs
            .iter()
            .filter(|entry| entry.agent_id == recorded.next.id);
        if !receipt.agents.contains(&recorded.next)
            || !original_logs.eq(recorded.logs.iter())
            || !recorded.matches(store, &mut session).await?
        {
            return Ok(false);
        }
    }
    for expected in &receipt.agents {
        let actual = store
            .agents
            .find_one(doc! { "_id": expected.id.as_str() })
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .as_ref()
            .map(read_agent)
            .transpose()?;
        if actual.as_ref() != Some(expected) {
            return Ok(false);
        }
    }
    for expected in &receipt.logs {
        let actual = store.agent_log.find_one(doc! {
            "agent_id": expected.agent_id.as_str(),
            "seq": signed(expected.seq, "reconciled runtime-loss log sequence").map_err(SandboxStoreError::Corrupt)?,
        }).read_concern(ReadConcern::snapshot()).session(&mut session).await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .as_ref().map(read_entry).transpose()?;
        if actual.as_ref() != Some(expected) {
            return Ok(false);
        }
    }
    for expected in &receipt.events {
        if reconcile_event_with_snapshot_session(store, expected, &mut session)
            .await?
            .is_none()
        {
            return Ok(false);
        }
    }
    Ok(true)
}

use layer2_core::agent_ownership::WorkScope;
use mongodb::bson::{DateTime, Document};
use mongodb::options::ReturnDocument;
use mongodb::Collection;

const ORPHAN_LEASE_MS: i64 = 30_000;
const ORPHAN_EFFECT_MS: i64 = 5_000;

fn global_rows(store: &MongoSandboxStore) -> Collection<Document> {
    // The existing pool retirement ledger already has a majority-write,
    // deployment-scoped namespace for provider cleanup authority.
    let database = store.client.database(&store.sandboxes.namespace().db);
    crate::store::durability::majority_collection(
        &database,
        crate::store::native_cold_pool_retirements::COLLECTION,
    )
}

fn global_id(deployment: &str) -> Document {
    doc! {"deployment": deployment, "orphan_reconciliation": true}
}

pub(super) async fn claim_global(
    store: &MongoSandboxStore,
    deployment: &str,
    scope: &WorkScope<'_>,
) -> Result<Option<u64>, SandboxStoreError> {
    let id = global_id(deployment);
    let rows = global_rows(store);
    match rows
        .update_one(doc! {"_id": &id}, doc! {"$setOnInsert": {"fence": 0_i64}})
        .upsert(true)
        .await
    {
        Ok(_) => {}
        Err(error) if crate::store::sandbox_mongo::is_duplicate_key(&error) => {}
        Err(error) => return Err(global_unavailable(error)),
    }
    let placement = signed(scope.placement_revision, "reconciliation placement")
        .map_err(SandboxStoreError::Corrupt)?;
    let member = scope.member_instance_id;
    let same_owner = doc! {"$and": [
        {"$eq": ["$member", {"$literal": member}]},
        {"$eq": ["$placement", placement]},
        {"$gt": ["$lease_until", "$$NOW"]},
    ]};
    let row = rows
        .find_one_and_update(
            doc! {"_id": &id, "$expr": {"$and": [
                {"$in": [{"$type": "$fence"}, ["int", "long"]]},
                {"$gte": ["$fence", 0_i64]},
                {"$lt": ["$fence", i64::MAX]},
                {"$or": [
                    &same_owner,
                    {"$lte": [{"$ifNull": ["$lease_until", DateTime::from_millis(0)]}, "$$NOW"]},
                ]},
            ]}},
            vec![doc! {"$set": {
                "fence": {"$cond": [same_owner, "$fence", {"$add": ["$fence", 1_i64]}]},
                "member": {"$literal": member},
                "placement": placement,
                "lease_until": {"$add": ["$$NOW", ORPHAN_LEASE_MS]},
            }}],
        )
        .return_document(ReturnDocument::After)
        .await
        .map_err(global_unavailable)?;
    row.map(|row| {
        let fence = row.get_i64("fence").map_err(|_| {
            SandboxStoreError::Corrupt("global reconciliation fence is malformed".into())
        })?;
        u64::try_from(fence).map_err(|_| {
            SandboxStoreError::Corrupt("global reconciliation fence is negative".into())
        })
    })
    .transpose()
}

pub(super) async fn confirm_global(
    store: &MongoSandboxStore,
    deployment: &str,
    scope: &WorkScope<'_>,
    fence: u64,
) -> Result<bool, SandboxStoreError> {
    let placement = signed(scope.placement_revision, "reconciliation placement")
        .map_err(SandboxStoreError::Corrupt)?;
    let fence = signed(fence, "global reconciliation fence").map_err(SandboxStoreError::Corrupt)?;
    global_rows(store)
        .find_one(doc! {
            "_id": global_id(deployment),
            "member": scope.member_instance_id,
            "placement": placement,
            "fence": fence,
            "$expr": {"$gt": ["$lease_until", {"$add": ["$$NOW", ORPHAN_EFFECT_MS]}]},
        })
        .projection(doc! {"_id": 1})
        .await
        .map(|row| row.is_some())
        .map_err(global_unavailable)
}

fn global_unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(format!("global reconciliation lease: {error}"))
}

pub(super) fn shard_filter(scope: &WorkScope<'_>) -> Document {
    let buckets: Vec<_> = scope.buckets.iter().copied().map(i32::from).collect();
    doc! { "shard_id": { "$in": buckets } }
}

pub(super) async fn authority_page(
    store: &MongoSandboxStore,
    mut filter: Document,
    page: &PageRequest,
    scoped: bool,
) -> Result<Page<Sandbox>, SandboxStoreError> {
    if page.limit == 0 || page.limit > MAX_PAGE_SIZE {
        return Err(SandboxStoreError::InvalidPage);
    }
    if let Some(cursor) = &page.cursor {
        filter.insert("_id", doc! { "$gt": cursor });
    }
    let mut cursor = store
        .sandboxes
        .find(super::super::sandbox_quarantine::exclude(
            crate::store::work_schema::query(filter),
        ))
        .sort(doc! { "_id": 1 })
        .limit(if store.startup_document_containment && !scoped {
            0
        } else {
            i64::from(page.limit) + 1
        })
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    let mut items = Vec::new();
    while let Some(document) = cursor
        .try_next()
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
    {
        if scoped {
            let id = document.get_str("_id").ok();
            let bucket = match document.get("shard_id") {
                Some(mongodb::bson::Bson::Int32(value)) => u64::try_from(*value).ok(),
                Some(mongodb::bson::Bson::Int64(value)) => u64::try_from(*value).ok(),
                _ => None,
            };
            if id.map(|id| u64::from(layer2_core::sandbox_shard_id(id))) != bucket
                || bucket.is_none()
            {
                return Err(SandboxStoreError::Corrupt(
                    "stored Sandbox shard disagrees with its identity".into(),
                ));
            }
        }
        if store.startup_document_containment {
            match super::super::sandbox_quarantine::retained(&store.sandboxes, document)
                .await
                .map_err(SandboxStoreError::Unavailable)?
            {
                Some(sandbox) => items.push(sandbox),
                // Reissue this bounded page after the held row has been
                // excluded. Its skipped identity cannot become a cursor.
                None if scoped => return Err(SandboxStoreError::Conflict),
                None => {}
            }
            if items.len() > usize::from(page.limit) {
                break;
            }
        } else {
            items.push(read_sandbox(&document)?);
        }
    }
    let has_more = items.len() > usize::from(page.limit);
    if has_more {
        items.pop();
    }
    let next = has_more.then(|| {
        items
            .last()
            .expect("bounded runtime authority page has a last item")
            .id
            .to_string()
    });
    Ok(Page { items, next })
}

impl MongoSandboxStore {
    pub(crate) fn reconciliation_members(&self) -> Collection<Document> {
        let database = self.client.database(&self.sandboxes.namespace().db);
        crate::store::durability::majority_collection(
            &database,
            crate::store::agent_ownership::MEMBERS,
        )
    }

    pub(crate) async fn observed_binding_lease(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<Option<layer2_core::sandbox::lifecycle::ActiveOpLease>, SandboxStoreError> {
        let shard = layer2_core::sandbox_shard_id(sandbox.id.as_str());
        if scope.buckets.binary_search(&shard).is_err() {
            return Err(SandboxStoreError::Conflict);
        }
        let revision =
            signed(sandbox.revision, "Sandbox revision").map_err(SandboxStoreError::Corrupt)?;
        let row = self
            .sandboxes
            .find_one(doc! {
                "shard_id": i32::from(shard),
                "_id": sandbox.id.as_str(),
                "revision": revision,
            })
            .projection(doc! {"op_lease": 1})
            .read_concern(ReadConcern::majority())
            .await
            .map_err(binding_unavailable)?
            .ok_or(SandboxStoreError::Conflict)?;
        match row.get("op_lease") {
            None | Some(mongodb::bson::Bson::Null) => Ok(None),
            Some(lease) => mongodb::bson::deserialize_from_bson(lease.clone())
                .map(Some)
                .map_err(|_| {
                    SandboxStoreError::Corrupt("observed Sandbox lease is invalid".into())
                }),
        }
    }

    pub(crate) async fn reconciliation_binding_session(
        &self,
        scope: &WorkScope<'_>,
        id: &layer2_core::SandboxId,
        registered_membership: bool,
    ) -> Result<(mongodb::ClientSession, &Collection<Document>), SandboxStoreError> {
        if scope
            .buckets
            .binary_search(&layer2_core::sandbox_shard_id(id.as_str()))
            .is_err()
        {
            return Err(SandboxStoreError::Conflict);
        }
        let mut session = self
            .client
            .start_session()
            .await
            .map_err(binding_unavailable)?;
        super::start_transaction(&mut session)
            .await
            .map_err(binding_unavailable)?;
        if registered_membership {
            let members = self.reconciliation_members();
            let identity = doc! {"_id": scope.member_instance_id};
            let result = async {
                // A first-command read makes cancellation safe before the
                // transaction acquires the same member write fence as drain.
                members
                    .find_one(identity.clone())
                    .projection(doc! {"_id": 1})
                    .session(&mut session)
                    .await?;
                let mut filter = identity;
                filter.extend(doc! {
                    "protocol": i64::from(scope.protocol),
                    "draining": false,
                    "$expr": {"$and": [
                        {"$eq": [{"$type": "$expires_at"}, "date"]},
                        {"$gt": ["$expires_at", "$$NOW"]},
                    ]},
                });
                members
                    .update_one(filter, doc! {"$inc": {"effect_revision": 1_i64}})
                    .session(&mut session)
                    .await
            }
            .await;
            if !matches!(&result, Ok(result) if result.matched_count == 1) {
                self.abort_reconciliation_binding(&mut session).await?;
                return Err(match result {
                    Ok(_) => SandboxStoreError::Conflict,
                    Err(error) => binding_unavailable(error),
                });
            }
        }
        Ok((session, &self.sandboxes))
    }

    pub(crate) async fn commit_reconciliation_binding(
        &self,
        session: &mut mongodb::ClientSession,
    ) -> Result<(), SandboxStoreError> {
        use super::CommitOutcome;
        match super::commit_transaction(session).await {
            CommitOutcome::Committed => Ok(()),
            CommitOutcome::Retry(_) => Err(SandboxStoreError::Conflict),
            // An ambiguous attempt cannot wake the worker. The next scoped
            // read rechecks current placement and the persisted boot.
            CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
                Err(binding_unavailable(error))
            }
        }
    }

    pub(crate) async fn abort_reconciliation_binding(
        &self,
        session: &mut mongodb::ClientSession,
    ) -> Result<(), SandboxStoreError> {
        use crate::store::transaction_terminal::GuardedTerminal as _;
        session.abort_guarded().await.map_err(binding_unavailable)
    }
}

fn binding_unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(format!("binding observation transaction: {error}"))
}

use futures_util::TryStreamExt;
use layer2_core::sandbox::store::{Page, PageRequest, SandboxStoreError, MAX_PAGE_SIZE};
use layer2_core::sandbox::Sandbox;
use mongodb::bson::{doc, Bson, Timestamp};
use mongodb::options::Hint;
use mongodb::options::ReadConcern;
use std::collections::BTreeSet;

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
    let row = store
        .sandboxes
        .find_one(doc! { "_id": receipt.sandbox.id.as_str() })
        .read_concern(ReadConcern::snapshot())
        .session(&mut session)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    let sandbox = row.as_ref().map(read_sandbox).transpose()?;
    if !crate::store::work_lease_update::sandbox_matches(sandbox.as_ref(), &receipt.sandbox) {
        return Ok(false);
    }
    if !receipt.matches_revive_admission(row.as_ref()) {
        return Ok(false);
    }
    let mut segmented_agents = BTreeSet::new();
    for recorded in &receipt.segmented {
        let original_logs = receipt
            .logs
            .iter()
            .filter(|entry| entry.agent_id == recorded.next.id);
        if !segmented_agents.insert(recorded.next.id.clone())
            || !receipt.agents.contains(&recorded.next)
            || !original_logs.eq(recorded.logs.iter())
            || !recorded.matches(store.logs(), &mut session).await?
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
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        let Some(row) = actual else {
            return Ok(false);
        };
        if read_agent(&row)? != *expected
            || receipt
                .retired_stops
                .get(&expected.id)
                .is_some_and(|stop| !stop.matches(&row))
        {
            return Ok(false);
        }
    }
    for expected in &receipt.logs {
        // The segmented receipt already proved these exact entries in the
        // same snapshot. Only ordinary log entries have a legacy row.
        if segmented_agents.contains(&expected.agent_id) {
            continue;
        }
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
use mongodb::bson::Document;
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
        crate::store::legacy_schema::NATIVE_COLD_POOL_RETIREMENTS,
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
    if member.is_empty() {
        return Err(SandboxStoreError::Corrupt(
            "global reconciliation member is empty".into(),
        ));
    }
    let scalar_authority = doc! {"$and": [
        {"$eq": [{"$type": "$member"}, "string"]},
        {"$ne": ["$member", ""]},
        {"$in": [{"$type": "$placement"}, ["int", "long"]]},
        {"$gte": ["$placement", 0_i64]},
        {"$eq": [{"$type": "$lease_until"}, "date"]},
    ]};
    let same_owner = doc! {"$and": [
        &scalar_authority,
        {"$eq": ["$member", {"$literal": member}]},
        {"$gt": ["$fence", 0_i64]},
        {"$eq": ["$placement", placement]},
        {"$gt": ["$lease_until", "$$NOW"]},
    ]};
    let seed = doc! {"$and": [
        {"$eq": ["$fence", 0_i64]},
        {"$eq": [{"$type": "$member"}, "missing"]},
        {"$eq": [{"$type": "$placement"}, "missing"]},
        {"$eq": [{"$type": "$lease_until"}, "missing"]},
    ]};
    let expired_authority = doc! {"$and": [
        scalar_authority,
        {"$gt": ["$fence", 0_i64]},
        {"$lte": ["$lease_until", "$$NOW"]},
    ]};
    let row = rows
        .find_one_and_update(
            doc! {"_id": &id, "$expr": {"$and": [
                {"$in": [{"$type": "$fence"}, ["int", "long"]]},
                {"$gte": ["$fence", 0_i64]},
                {"$lt": ["$fence", i64::MAX]},
                {"$or": [
                    &same_owner,
                    &seed,
                    &expired_authority,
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
    row.map(|row| match row.get("fence") {
        Some(Bson::Int32(fence)) if *fence > 0 => Ok(*fence as u64),
        Some(Bson::Int64(fence)) if *fence > 0 => Ok(*fence as u64),
        _ => Err(SandboxStoreError::Corrupt(
            "global reconciliation fence is malformed".into(),
        )),
    })
    .transpose()
}

pub(super) async fn confirm_global(
    store: &MongoSandboxStore,
    deployment: &str,
    scope: &WorkScope<'_>,
    fence: u64,
) -> Result<bool, SandboxStoreError> {
    if fence == 0 || scope.member_instance_id.is_empty() {
        return Ok(false);
    }
    let placement = signed(scope.placement_revision, "reconciliation placement")
        .map_err(SandboxStoreError::Corrupt)?;
    let fence = signed(fence, "global reconciliation fence").map_err(SandboxStoreError::Corrupt)?;
    global_rows(store)
        .find_one(doc! {
            "_id": global_id(deployment),
            "$expr": {"$and": [
                {"$eq": [{"$type": "$member"}, "string"]},
                {"$eq": ["$member", {"$literal": scope.member_instance_id}]},
                {"$in": [{"$type": "$placement"}, ["int", "long"]]},
                {"$eq": ["$placement", placement]},
                {"$in": [{"$type": "$fence"}, ["int", "long"]]},
                {"$eq": ["$fence", fence]},
                {"$eq": [{"$type": "$lease_until"}, "date"]},
                {"$gt": ["$lease_until", {"$add": ["$$NOW", ORPHAN_EFFECT_MS]}]},
            ]},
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
    let mut seen = 0usize;
    while let Some(document) = cursor
        .try_next()
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
    {
        seen += 1;
        if seen.is_multiple_of(2) {
            tokio::task::yield_now().await;
        }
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
                // Reissue bounded page after held row is excluded.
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
    let next = (items.len() > usize::from(page.limit)).then(|| {
        items.pop();
        items
            .last()
            .expect("bounded runtime authority page has a last item")
            .id
            .to_string()
    });
    Ok(Page { items, next })
}

impl MongoSandboxStore {
    /// Includes the quarantined rows omitted from ordinary binding and recovery.
    /// A malformed custody field makes this page unusable for orphan effects.
    pub(crate) async fn orphan_custody_page(
        &self,
        page: &PageRequest,
    ) -> Result<OrphanCustodyPage, SandboxStoreError> {
        if page.limit == 0 || page.limit > MAX_PAGE_SIZE {
            return Err(SandboxStoreError::InvalidPage);
        }
        let mut query = self
            .sandboxes
            .find(doc! {})
            .sort(doc! {"_id": 1})
            .hint(Hint::Name("_id_".into()))
            .limit(i64::from(page.limit) + 1 + i64::from(page.cursor.is_some()));
        if let Some(after) = &page.cursor {
            // Index bounds include all BSON key types. A string $gt would
            // silently omit a row with a malformed, non-string identity.
            query = query.min(doc! {"_id": after});
        }
        let mut cursor = query.await.map_err(orphan_custody_unavailable)?;
        let mut custody = OrphanCustodyPage::default();
        let mut last = None;
        while let Some(row) = cursor
            .try_next()
            .await
            .map_err(orphan_custody_unavailable)?
        {
            let id = custody_string(&row, "_id")?;
            if page.cursor.as_deref() == Some(id) {
                continue;
            }
            if custody.visited == u64::from(page.limit) {
                custody.next = last;
                break;
            }
            if super::super::sandbox_quarantine::contains(&row) {
                custody.quarantined.include(id, &row)?;
            } else {
                custody.sandboxes.push(read_sandbox(&row)?);
            }
            custody.visited += 1;
            last = Some(id.to_owned());
        }
        Ok(custody)
    }

    pub(crate) fn reconciliation_collections(
        &self,
    ) -> (
        &mongodb::Client,
        &Collection<Document>,
        Collection<Document>,
    ) {
        let database = self.client.database(&self.sandboxes.namespace().db);
        let members = crate::store::durability::majority_collection(
            &database,
            crate::store::agent_ownership::MEMBERS,
        );
        (&self.client, &self.sandboxes, members)
    }
}

fn orphan_custody_unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(format!("global orphan custody: {error}"))
}

#[derive(Default)]
pub(crate) struct OrphanCustodyPage {
    pub(crate) sandboxes: Vec<Sandbox>,
    pub(crate) quarantined: QuarantinedCustody,
    pub(crate) visited: u64,
    pub(crate) next: Option<String>,
}

#[derive(Default)]
pub(crate) struct QuarantinedCustody {
    pub(crate) ids: BTreeSet<String>,
    pub(crate) handles: BTreeSet<String>,
    pub(crate) volumes: BTreeSet<String>,
    pub(crate) storage_generations: BTreeSet<String>,
    pub(crate) claims: BTreeSet<String>,
}

impl QuarantinedCustody {
    fn include(&mut self, id: &str, row: &Document) -> Result<(), SandboxStoreError> {
        self.ids.insert(id.to_owned());
        let record = row
            .get_document("record")
            .map_err(|_| malformed_custody())?;
        self.ids.insert(custody_string(record, "id")?.to_owned());
        self.include_runtime(record, "runtime")?;
        if record.contains_key("lifecycle") {
            let lifecycle = record
                .get_document("lifecycle")
                .map_err(|_| malformed_custody())?;
            self.include_runtime(lifecycle, "suspended_runtime")?;
            if let Some(home) = custody_document(lifecycle, "home")? {
                self.include_home(home)?;
            }
            if let Some(superseded) = lifecycle.get("superseded_homes") {
                for entry in superseded.as_array().ok_or_else(malformed_custody)? {
                    let home = entry
                        .as_document()
                        .and_then(|entry| entry.get_document("home").ok())
                        .ok_or_else(malformed_custody)?;
                    self.include_home(home)?;
                }
            }
        }
        Ok(())
    }

    fn include_runtime(&mut self, record: &Document, key: &str) -> Result<(), SandboxStoreError> {
        if let Some(binding) = custody_document(record, key)? {
            self.handles
                .insert(custody_string(binding, "runtime_id")?.to_owned());
        }
        Ok(())
    }

    fn include_home(&mut self, home: &Document) -> Result<(), SandboxStoreError> {
        let request = home
            .get_document("request")
            .map_err(|_| malformed_custody())?;
        self.ids
            .insert(custody_string(request, "sandbox_id")?.to_owned());
        self.volumes
            .insert(custody_string(request, "volume_id")?.to_owned());
        if let Some(receipt) = custody_document(home, "receipt")? {
            self.volumes
                .insert(custody_string(receipt, "volume_id")?.to_owned());
            self.storage_generations
                .insert(custody_string(receipt, "storage_generation")?.to_owned());
            if let Some(origin) = custody_document(receipt, "native_authority")? {
                let claim = origin
                    .get_document("claim")
                    .map_err(|_| malformed_custody())?;
                self.claims.insert(custody_string(claim, "uid")?.to_owned());
            }
        }
        if let Some(pool) = custody_document(home, "native_pool")? {
            if let Some(claim) = custody_document(pool, "claim")? {
                self.claims.insert(custody_string(claim, "uid")?.to_owned());
            }
        }
        Ok(())
    }
}

fn custody_string<'a>(row: &'a Document, key: &str) -> Result<&'a str, SandboxStoreError> {
    row.get_str(key)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(malformed_custody)
}

fn custody_document<'a>(
    row: &'a Document,
    key: &str,
) -> Result<Option<&'a Document>, SandboxStoreError> {
    match row.get(key) {
        None | Some(Bson::Null) => Ok(None),
        Some(Bson::Document(document)) => Ok(Some(document)),
        Some(_) => Err(malformed_custody()),
    }
}

fn malformed_custody() -> SandboxStoreError {
    SandboxStoreError::Corrupt("stored orphan custody identity is malformed".into())
}

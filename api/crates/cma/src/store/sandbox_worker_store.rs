//! Mongo work discovery, lease claims, and terminal sandbox purge.

use cma_core_store::turn_timeout_purge;
use futures_util::TryStreamExt as _;
use layer2_core::sandbox::store::{SandboxStoreError, SandboxWorkerStore, MAX_PAGE_SIZE};
use layer2_core::sandbox::{Sandbox, SandboxStatus};
use layer2_core::SandboxId;
use mongodb::bson::{doc, Bson};

use super::account_erasure::retirement_deferral::{self, grace, purge_due, PurgeError, Removal};
use super::account_erasure::PurgeOutcome;
use super::sandbox_mongo::{
    signed, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION, TRANSACTION_ATTEMPTS,
};
use super::sandboxes::read_sandbox;
use super::work_claim_authority::without_ledger_maintenance;
use super::work_schema::admitted::SealedRetirement;

#[async_trait::async_trait]
impl SandboxWorkerStore for MongoSandboxStore {
    async fn scope_sandbox_publication<'a>(
        &'a self,
        work: std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<bool, SandboxStoreError>> + Send + 'a>,
        >,
    ) -> Result<bool, SandboxStoreError> {
        super::work_publication::scope(self, work).await
    }

    async fn completed_installation_digest(
        &self,
        sandbox: &layer2_core::sandbox::Sandbox,
    ) -> Result<Option<String>, SandboxStoreError> {
        super::native_prepared::completed_installation_digest(self, sandbox).await
    }

    async fn canary_runtime_image(
        &self,
        sandbox: &layer2_core::sandbox::Sandbox,
    ) -> Result<Option<layer3_adapter::RuntimeImage>, SandboxStoreError> {
        let database = self.client.database(&self.sandboxes.namespace().db);
        super::agent_lifecycle_operations::canary_admission::runtime_image(&database, sandbox).await
    }

    async fn admitted_runtime_release(
        &self,
        sandbox: &layer2_core::sandbox::Sandbox,
    ) -> Result<Option<layer3_adapter::ReleasedRuntime>, SandboxStoreError> {
        let database = self.client.database(&self.sandboxes.namespace().db);
        super::agent_lifecycle_operations::released::admitted_release(
            &database,
            self.released_lanes.as_ref(),
            sandbox,
        )
        .await
    }

    async fn runtime_loss_image(
        &self,
        sandbox: &layer2_core::sandbox::Sandbox,
    ) -> Result<Option<String>, SandboxStoreError> {
        super::sandbox_reconciliation::runtime_loss_image(self, sandbox).await
    }

    async fn due_sandbox_work(
        &self,
        now: &str,
        limit: u16,
    ) -> Result<Vec<SandboxId>, SandboxStoreError> {
        if limit == 0 || limit > MAX_PAGE_SIZE {
            return Err(SandboxStoreError::InvalidPage);
        }
        if self
            .empty_discovery
            .empty(
                super::empty_discovery::Kind::Sandboxes,
                &self.sandboxes,
                super::sandbox_quarantine::exclude(doc! {"work_pending":true}),
            )
            .await
        {
            return Ok(Vec::new());
        }
        let mut cursor = self
            .sandboxes
            .find(crate::store::work_schema::query(
                super::sandbox_quarantine::exclude(without_ledger_maintenance(doc! {
                    "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                    "work_pending": true,
                    "$nor": [{"record.lifecycle.retirement_archive.verified": {"$type":"null"}}],
                    "work_ready_at": { "$lte": now },
                    "$or": [
                        { "work_lease_expires_at": Bson::Null },
                        { "work_lease_expires_at": { "$lte": now } },
                    ],
                })),
            ))
            .projection(doc! { "_id": 1 })
            .sort(doc! { "work_ready_at": 1, "_id": 1 })
            .limit(i64::from(limit))
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        let mut ids = Vec::new();
        while let Some(document) = cursor
            .try_next()
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        {
            ids.push(SandboxId(
                document
                    .get_str("_id")
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?
                    .to_string(),
            ));
        }
        self.empty_discovery
            .observed(super::empty_discovery::Kind::Sandboxes, ids.is_empty());
        Ok(ids)
    }

    async fn claim_sandbox_work(
        &self,
        id: &SandboxId,
        holder: &str,
        now: String,
        lease_expires_at: String,
    ) -> Result<Option<layer2_core::sandbox::Sandbox>, SandboxStoreError> {
        self.claim_sandbox_work_inner(id, holder, &now, &lease_expires_at, None)
            .await
    }

    async fn renew_sandbox_work(
        &self,
        claimed: &layer2_core::sandbox::Sandbox,
        _now: &str,
        requested_until: &str,
    ) -> Result<Option<String>, SandboxStoreError> {
        super::work_lease_renewal::renew(
            &self.sandboxes,
            super::work_claim_authority::sandbox_claim(claimed)?,
            requested_until,
            None,
        )
        .await
    }

    async fn renew_sandbox_authority(
        &self,
        claimed: &layer2_core::sandbox::Sandbox,
        _now: &str,
        requested_until: &str,
    ) -> Result<Option<layer2_core::sandbox::store::WorkLeaseGrant>, SandboxStoreError> {
        super::work_lease_renewal::grant(
            &self.sandboxes,
            super::work_claim_authority::sandbox_claim(claimed)?,
            requested_until,
            None,
        )
        .await
    }

    async fn purge_sandbox(
        &self,
        id: &SandboxId,
        expected_revision: u64,
        now: &str,
    ) -> Result<(), SandboxStoreError> {
        self.purge_sandbox_with_outcome(id, expected_revision, now)
            .await
            .map(|_| ())
    }
}

impl MongoSandboxStore {
    pub(crate) async fn claim_retired_purge(
        &self,
        retirement: &SealedRetirement,
        holder: &str,
        now: &str,
        lease_expires_at: &str,
    ) -> Result<Option<Sandbox>, SandboxStoreError> {
        self.claim_sandbox_work_inner(
            &retirement.sandbox_id,
            holder,
            now,
            lease_expires_at,
            Some(retirement),
        )
        .await
    }

    async fn claim_sandbox_work_inner(
        &self,
        id: &SandboxId,
        holder: &str,
        now: &str,
        lease_expires_at: &str,
        retirement: Option<&SealedRetirement>,
    ) -> Result<Option<Sandbox>, SandboxStoreError> {
        for _ in 0..TRANSACTION_ATTEMPTS {
            let Some(mut sandbox) = self.ordinary_work_sandbox(id).await? else {
                return Ok(None);
            };
            if !sandbox.work.is_due(now)
                || sandbox.lifecycle.checkpoint_capture.is_some()
                || sandbox.retirement_archive_pending()
            {
                return Ok(None);
            }
            let expires_at = sandbox.work.claim_expiry(
                self.renewable_work || retirement.is_some(),
                now,
                lease_expires_at.to_owned(),
            )?;
            let acquisition = super::work_claim_authority::eligible(&expires_at)?;
            let acquisition = if let Some(retirement) = retirement {
                let Some(fence) = grace::retired_purge_claim(&sandbox, retirement, acquisition)?
                else {
                    return Ok(None);
                };
                fence
            } else {
                acquisition
            };
            let expected = sandbox.revision;
            sandbox
                .work
                .claim(holder.to_string(), now, expires_at)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            sandbox.revision = expected.checked_add(1).ok_or(SandboxStoreError::Conflict)?;
            sandbox.updated_at = now.to_owned();
            match self
                .save_sandbox_validated(expected, sandbox.clone(), Some(&acquisition))
                .await
            {
                Ok(()) => {
                    if sandbox.work.authority_protocol.is_none() {
                        return Ok(Some(sandbox));
                    }
                    let stored = self
                        .ordinary_work_sandbox(id)
                        .await?
                        .ok_or(SandboxStoreError::Conflict)?;
                    if stored
                        .work
                        .lease
                        .as_ref()
                        .map(|lease| (&lease.holder, lease.fence))
                        != sandbox
                            .work
                            .lease
                            .as_ref()
                            .map(|lease| (&lease.holder, lease.fence))
                        || stored.status != sandbox.status
                        || stored.operation_lease() != sandbox.operation_lease()
                        || stored.owner != sandbox.owner
                    {
                        return Err(SandboxStoreError::Conflict);
                    }
                    return Ok(Some(stored));
                }
                Err(SandboxStoreError::Conflict) => tokio::task::yield_now().await,
                Err(error) => return Err(error),
            }
        }
        Err(SandboxStoreError::Conflict)
    }

    async fn ordinary_work_sandbox(
        &self,
        id: &SandboxId,
    ) -> Result<Option<layer2_core::sandbox::Sandbox>, SandboxStoreError> {
        self.sandboxes
            .find_one(super::sandbox_quarantine::exclude(
                without_ledger_maintenance(doc! { "_id": id.as_str() }),
            ))
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .as_ref()
            .map(read_sandbox)
            .transpose()
    }
}

pub(super) async fn purge_in_transaction(
    store: &MongoSandboxStore,
    id: &SandboxId,
    expected_revision: u64,
    now: &str,
    session: &mut mongodb::ClientSession,
) -> Result<PurgeOutcome, PurgeError> {
    super::work_publication::fence_transaction(store, session)
        .await
        .map_err(|error| match error {
            super::work_publication::FenceError::Driver(error) => PurgeError::Driver(error),
            super::work_publication::FenceError::Domain(_) => PurgeError::Conflict,
        })?;
    let aggregate = store
        .sandboxes
        .find_one(crate::store::work_schema::query(
            super::account_erasure::sandbox_claims::without_claim(doc! {
                "_id": id.as_str(),
                "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                "revision": signed(expected_revision, "sandbox purge revision")
                    .map_err(|_| PurgeError::Conflict)?,
            }),
        ))
        .session(&mut *session)
        .await
        .map_err(PurgeError::Driver)?;
    let Some(aggregate) = aggregate else {
        return Err(PurgeError::Conflict);
    };
    if super::ledger_collection_progress::retention_required(&aggregate)
        .map_err(|_| PurgeError::Conflict)?
    {
        return Err(PurgeError::Conflict);
    }
    let database = store.client.database(&store.sandboxes.namespace().db);
    if super::channel_storage_retention::required(
        &database,
        id.as_str(),
        Some(&aggregate),
        Some(&mut *session),
    )
    .await
    .map_err(PurgeError::Driver)?
    {
        return Err(PurgeError::Conflict);
    }
    if super::agent_log_segments::retention::required(store.logs(), id.as_str(), session)
        .await
        .map_err(PurgeError::Driver)?
    {
        return Err(PurgeError::Conflict);
    }
    let sandbox = read_sandbox(&aggregate).map_err(|_| PurgeError::Conflict)?;
    let agent_documents = turn_timeout_purge::load_purgeable_agents(
        store.core(),
        id,
        session,
        super::agents::read_agent,
    )
    .await
    .map_err(|error| match error {
        turn_timeout_purge::PurgeAgentsError::Conflict => PurgeError::Conflict,
        turn_timeout_purge::PurgeAgentsError::Driver(error) => PurgeError::Driver(error),
    })?;
    if sandbox.retirement_archive_pending()
        || sandbox.status != SandboxStatus::Retired
        || !purge_due(&sandbox, now)
        || sandbox.runtime.is_some()
        || !sandbox.credential.revoke_debt.is_empty()
    {
        return Err(PurgeError::Conflict);
    }
    if layer2_core::sandbox_usage::Allocation::from_sandbox(&sandbox)
        != layer2_core::sandbox_usage::Allocation::default()
    {
        return Err(PurgeError::Conflict);
    }
    match retirement_deferral::qualify_purge(&database, session, &aggregate, &sandbox)
        .await
        .map_err(|error| match error {
            super::sandbox_transactions::ApplyError::Driver(error) => PurgeError::Driver(error),
            super::sandbox_transactions::ApplyError::Domain(_) => PurgeError::Conflict,
        })? {
        Removal::Deferred => return Ok(PurgeOutcome::Deferred),
        Removal::Blocked => return Err(PurgeError::Conflict),
        Removal::Ready => {}
    }
    let seq = aggregate
        .get_i64("last_seq")
        .map_err(|_| PurgeError::Conflict)?;
    let seq = u64::try_from(seq).map_err(|_| PurgeError::Conflict)?;
    super::sandbox_usage::record(
        store,
        session,
        &sandbox,
        seq,
        &layer2_core::now_rfc3339(),
        (seq, sandbox.revision),
        true,
    )
    .await
    .map_err(|error| match error {
        super::sandbox_events::TransactionEventError::Driver(error) => PurgeError::Driver(error),
        super::sandbox_events::TransactionEventError::Domain(_) => PurgeError::Conflict,
    })?;
    super::agent_title_effect::purge::require_finality(
        store,
        &agent_documents,
        Some(&sandbox),
        session,
    )
    .await
    .map_err(|error| match error {
        super::agent_log_integrity::TransactionLogError::Driver(error) => PurgeError::Driver(error),
        super::agent_log_integrity::TransactionLogError::Domain(_) => PurgeError::Conflict,
    })?;
    let agent_ids = agent_documents
        .iter()
        .map(|document| document.get_str("_id").map_err(|_| PurgeError::Conflict))
        .collect::<Result<Vec<_>, _>>()?;
    if !agent_ids.is_empty() {
        store
            .agent_log
            .delete_many(doc! { "agent_id": { "$in": &agent_ids } })
            .session(&mut *session)
            .await
            .map_err(PurgeError::Driver)?;
        store
            .suggestions
            .delete_many(doc! { "agent_id": { "$in": &agent_ids } })
            .session(&mut *session)
            .await
            .map_err(PurgeError::Driver)?;
    }
    let deleted_agents = store
        .agents
        .delete_many(doc! { "sandbox_id": id.as_str(), "record.sandbox_id": id.as_str() })
        .session(&mut *session)
        .await
        .map_err(PurgeError::Driver)?;
    if deleted_agents.deleted_count
        != u64::try_from(agent_documents.len()).map_err(|_| PurgeError::Conflict)?
    {
        return Err(PurgeError::Conflict);
    }
    for collection in [
        &store.checkpoints,
        &store.sandbox_events,
        &store.agent_reuse_bindings,
        &store.worktrees,
        &store.workspaces,
    ] {
        collection
            .delete_many(doc! { "sandbox_id": id.as_str() })
            .session(&mut *session)
            .await
            .map_err(PurgeError::Driver)?;
    }
    let deleted = store
        .sandboxes
        .delete_one(crate::store::work_schema::query(
            super::work_publication::sandbox(
                super::account_erasure::sandbox_claims::without_claim(doc! {
                    "_id": id.as_str(),
                    "owner": sandbox.owner.as_str(),
                    "revision": signed(expected_revision, "sandbox purge revision")
                        .map_err(|_| PurgeError::Conflict)?,
                    "status": SandboxStatus::Retired.as_str(),
                    "op_lease": aggregate.get("op_lease").cloned().unwrap_or(Bson::Null),
                    "purge_after": sandbox.purge_after.as_deref(),
                }),
                id.as_str(),
            )
            .map_err(|_| PurgeError::Conflict)?,
        ))
        .session(session)
        .await
        .map_err(PurgeError::Driver)?;
    if deleted.deleted_count == 1 {
        Ok(PurgeOutcome::Purged)
    } else {
        Err(PurgeError::Conflict)
    }
}

//! Mongo work discovery and fenced lease claims for workspaces.

use futures_util::TryStreamExt as _;
use layer2_core::agent_ownership::{
    DuePage, ScopedCandidate, ScopedCursor, WorkScope, PROTOCOL_VERSION,
};
use layer2_core::ids::WorkspaceId;
use layer2_core::sandbox::store::{
    SandboxStoreError, WorkAuthority, WorkspaceStore, WorkspaceWorkerStore, MAX_PAGE_SIZE,
};
use layer2_core::sandbox::{Agent, Sandbox, Workspace, WorkspaceStatus};
use mongodb::bson::{doc, Bson, Document};

use super::child_writer_claims::{persist, ChildWriterClaim};
use super::sandbox_mongo::{MongoSandboxStore, DOCUMENT_SCHEMA_VERSION, TRANSACTION_ATTEMPTS};
use super::work_publication::workspace::{commit_effect, WorkspaceEffect};
use super::work_schema;

pub(super) mod cascade;
pub(super) mod orphan;
mod scoped;
use orphan::OrphanDeferral;

type DueKey = (String, WorkspaceId);
type DueWorkPage = (Vec<WorkspaceId>, Option<DueKey>);

fn after_workspace(filter: Document, (ready_at, id): &DueKey) -> Document {
    doc! {"$and": [filter, {"$or": [
        {"work_ready_at": {"$gt": ready_at}},
        {"work_ready_at": ready_at, "_id": {"$gt": id.as_str()}},
    ]}]}
}

#[async_trait::async_trait]
impl WorkspaceWorkerStore for MongoSandboxStore {
    async fn workspace_operation(
        &self,
        workspace: &Workspace,
    ) -> Result<(layer2_core::sandbox::lifecycle::ActiveOpLease, u64), SandboxStoreError> {
        super::workspace_admission::commit::operation(self, workspace).await
    }

    async fn settle_offline_workspace_work(
        &self,
        workspace: &Workspace,
        at: String,
    ) -> Result<bool, SandboxStoreError> {
        WorkAuthority::current()?;
        match self
            .commit_workspace_removal(&workspace.id, &workspace.owner, at, Some(workspace))
            .await
        {
            Ok(result) => Ok(result.status == WorkspaceStatus::Removed),
            Err(SandboxStoreError::SandboxNotReady) => Ok(false),
            Err(error) => Err(error),
        }
    }

    async fn workspace_removal_agents(
        &self,
        claimed: &Workspace,
    ) -> Result<Vec<Agent>, SandboxStoreError> {
        let row = self
            .workspaces
            .find_one(doc! {"$and": [
                super::work_claim_authority::workspace_claim(claimed)?,
                {"status": "removing", "op_lease.op_kind": "remove_workspace"},
            ]})
            .await
            .map_err(unavailable)?
            .ok_or(SandboxStoreError::Conflict)?;
        let ids = row
            .get_document("workspace_removal_victims")
            .and_then(|victims| victims.get_array("agents"))
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        if ids.iter().any(|id| id.as_str().is_none()) {
            return Err(SandboxStoreError::Corrupt(
                "Workspace removal contains a malformed Agent identity".into(),
            ));
        }
        let mut rows = self
            .agents
            .find(doc! {
                "_id": {"$in": ids},
                "owner": claimed.owner.as_str(),
                "sandbox_id": claimed.sandbox_id.as_str(),
                "workspace_id": claimed.id.as_str(),
            })
            .await
            .map_err(unavailable)?;
        let mut agents = Vec::with_capacity(ids.len());
        while let Some(row) = rows.try_next().await.map_err(unavailable)? {
            agents.push(super::agents::read_agent(&row)?);
        }
        if agents.len() != ids.len() {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(agents)
    }

    async fn advance_workspace_removal_children(
        &self,
        claimed: &Workspace,
        parent: &Sandbox,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        at: &str,
    ) -> Result<Option<Vec<Agent>>, SandboxStoreError> {
        cascade::advance(self, claimed, parent, lease, at).await
    }

    async fn fence_expired_workspace_effect(
        &self,
        claimed: &Workspace,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
    ) -> Result<(), SandboxStoreError> {
        WorkAuthority::current()?;
        super::work_publication::workspace::fence_expired_effect(self, claimed, lease).await
    }

    async fn pin_workspace_effect_target(
        &self,
        claimed: &Workspace,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        parent: &Sandbox,
        removal_agents: &[Agent],
    ) -> Result<(), SandboxStoreError> {
        super::workspace_admission::commit::pin_effect_target(
            self,
            claimed,
            lease,
            parent,
            removal_agents,
        )
        .await
    }

    async fn publish_workspace_initialization(
        &self,
        claimed: &Workspace,
        parent: &Sandbox,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        initialized: Workspace,
        at: &str,
    ) -> Result<Workspace, SandboxStoreError> {
        let ready = commit_effect(
            self,
            claimed,
            parent,
            lease,
            WorkspaceEffect::Initialized(Box::new(initialized)),
            at,
        )
        .await?;
        self.agent_admitted.notify_one();
        self.agent_parent_ready.notify_waiters();
        self.access_admitted.notify_one();
        Ok(ready)
    }

    async fn publish_workspace_initialization_discard(
        &self,
        claimed: &Workspace,
        parent: &Sandbox,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        at: &str,
    ) -> Result<Workspace, SandboxStoreError> {
        commit_effect(
            self,
            claimed,
            parent,
            lease,
            WorkspaceEffect::InitializationDiscarded,
            at,
        )
        .await
    }

    async fn publish_workspace_removal(
        &self,
        claimed: &Workspace,
        parent: &Sandbox,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        at: &str,
    ) -> Result<Workspace, SandboxStoreError> {
        commit_effect(self, claimed, parent, lease, WorkspaceEffect::Removed, at).await
    }

    async fn due_workspace_work_in(
        &self,
        scope: &WorkScope<'_>,
        now: &str,
        after: Option<&ScopedCursor<DueKey>>,
        limit: u16,
    ) -> Result<DuePage<Workspace, DueKey>, SandboxStoreError> {
        self.discover_scoped_workspaces(scope, now, after, limit)
            .await
    }

    async fn claim_workspace_work_in(
        &self,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<Workspace>,
        now: String,
        lease_expires_at: String,
    ) -> Result<Option<Workspace>, SandboxStoreError> {
        self.claim_scoped_workspace(scope, candidate, now, lease_expires_at)
            .await
    }

    async fn scope_workspace_publication<'a>(
        &'a self,
        work: std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<bool, SandboxStoreError>> + Send + 'a>,
        >,
    ) -> Result<bool, SandboxStoreError> {
        super::work_publication::scope(self, work).await
    }

    async fn prepared_workspace_completion(
        &self,
        sandbox: &layer2_core::sandbox::Sandbox,
        workspace: &layer2_core::sandbox::Workspace,
    ) -> Result<
        Option<layer2_core::sandbox::store::WorkspacePreparationCompletion>,
        SandboxStoreError,
    > {
        super::native_prepared::completed_workspace(self, sandbox, workspace).await
    }

    async fn due_workspace_work(
        &self,
        now: &str,
        limit: u16,
    ) -> Result<Vec<WorkspaceId>, SandboxStoreError> {
        self.due_workspace_work_after(now, None, limit)
            .await
            .map(|(ids, _)| ids)
    }

    async fn due_workspace_work_after(
        &self,
        now: &str,
        after: Option<&DueKey>,
        limit: u16,
    ) -> Result<DueWorkPage, SandboxStoreError> {
        if limit == 0 || limit > MAX_PAGE_SIZE {
            return Err(SandboxStoreError::InvalidPage);
        }
        if after.is_none()
            && self
                .empty_discovery
                .empty(
                    super::empty_discovery::Kind::Workspaces,
                    &self.workspaces,
                    doc! {"work_pending":true},
                )
                .await
        {
            return Ok((Vec::new(), None));
        }
        let mut filter = work_schema::query(doc! {
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "work_pending": true,
            "work_ready_at": { "$lte": now },
            "$or": [
                { "work_lease_expires_at": Bson::Null },
                { "work_lease_expires_at": { "$lte": now } },
            ],
        });
        if let Some(after) = after {
            filter = after_workspace(filter, after);
        }
        let mut cursor = self
            .workspaces
            .find(filter)
            .projection(doc! { "_id": 1, "work_ready_at": 1 })
            .sort(doc! { "work_ready_at": 1, "_id": 1 })
            .limit(i64::from(limit))
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        let mut ids = Vec::new();
        let mut next = None;
        while let Some(document) = cursor.try_next().await.map_err(unavailable)? {
            let id = WorkspaceId(
                document
                    .get_str("_id")
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?
                    .to_string(),
            );
            if ids.len() + 1 == usize::from(limit) {
                let ready_at = document
                    .get_str("work_ready_at")
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                next = Some((ready_at.to_owned(), id.clone()));
            }
            ids.push(id);
        }
        if after.is_none() {
            self.empty_discovery
                .observed(super::empty_discovery::Kind::Workspaces, ids.is_empty());
        }
        Ok((ids, next))
    }

    async fn renew_workspace_work(
        &self,
        claimed: &layer2_core::sandbox::Workspace,
        _now: &str,
        requested_until: &str,
    ) -> Result<Option<String>, SandboxStoreError> {
        super::workspace_admission::commit::renew_workspace_claim(
            self,
            claimed,
            requested_until,
            false,
        )
        .await
        .map(|grant| grant.map(|grant| grant.expires_at))
    }

    async fn renew_workspace_authority(
        &self,
        claimed: &layer2_core::sandbox::Workspace,
        _now: &str,
        requested_until: &str,
    ) -> Result<Option<layer2_core::sandbox::store::WorkLeaseGrant>, SandboxStoreError> {
        super::workspace_admission::commit::renew_workspace_claim(
            self,
            claimed,
            requested_until,
            true,
        )
        .await
    }

    async fn claim_workspace_work(
        &self,
        id: &WorkspaceId,
        holder: &str,
        now: String,
        lease_expires_at: String,
    ) -> Result<Option<layer2_core::sandbox::Workspace>, SandboxStoreError> {
        if let Some(candidate) =
            super::workspace_admission::commit::admitted_candidate(self, id).await?
        {
            let scope = WorkScope {
                member_instance_id: holder,
                protocol: PROTOCOL_VERSION,
                buckets: &[candidate.shard_id],
                placement_revision: candidate.placement_revision,
            };
            return self
                .claim_workspace_work_in(&scope, &candidate, now, lease_expires_at)
                .await;
        }
        let mut retried_parent = false;
        for _ in 0..TRANSACTION_ATTEMPTS {
            let Some(mut workspace) = self.get_workspace(id).await? else {
                return Ok(None);
            };
            if !workspace.operation_is_due(&now) {
                return Ok(None);
            }
            let original = workspace.clone();
            if self.renewable_work {
                workspace.work.authority_protocol =
                    Some(layer2_core::sandbox::store::WorkAuthorityProtocol::RenewedV1);
            }
            let expected = workspace.revision;
            workspace
                .claim_work(holder.to_string(), &now, lease_expires_at.clone())
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            workspace.revision = expected.checked_add(1).ok_or(SandboxStoreError::Conflict)?;
            match persist(
                self,
                expected,
                ChildWriterClaim::Workspace(Box::new(workspace.clone())),
            )
            .await
            {
                Ok(true) => {
                    if workspace.work.authority_protocol.is_none() {
                        return Ok(Some(workspace));
                    }
                    let stored = self
                        .get_workspace(id)
                        .await?
                        .ok_or(SandboxStoreError::Conflict)?;
                    if stored
                        .work
                        .lease
                        .as_ref()
                        .map(|lease| (&lease.holder, lease.fence))
                        != workspace
                            .work
                            .lease
                            .as_ref()
                            .map(|lease| (&lease.holder, lease.fence))
                        || stored.status != workspace.status
                        || stored.owner != workspace.owner
                    {
                        return Err(SandboxStoreError::Conflict);
                    }
                    return Ok(Some(stored));
                }
                Ok(false) => return Ok(None),
                Err(SandboxStoreError::Conflict) => tokio::task::yield_now().await,
                Err(SandboxStoreError::NotFound) if !WorkAuthority::active() => {
                    match self.defer_orphaned_workspace(&original).await? {
                        OrphanDeferral::Skipped => return Ok(None),
                        OrphanDeferral::ParentPresent if retried_parent => {
                            return Err(SandboxStoreError::NotFound);
                        }
                        OrphanDeferral::ParentPresent => retried_parent = true,
                    }
                }
                Err(error) => return Err(error),
            }
        }
        Err(SandboxStoreError::Conflict)
    }
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

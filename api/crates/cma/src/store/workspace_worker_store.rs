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
use mongodb::options::ReturnDocument;

use super::child_writer_claims::{persist, ChildWriterClaim};
use super::sandbox_mongo::{
    commit_transaction, signed, start_transaction, CommitOutcome, MongoSandboxStore,
    DOCUMENT_SCHEMA_VERSION, TRANSACTION_ATTEMPTS,
};
use super::sandboxes::read_sandbox;
use super::transaction_terminal::GuardedTerminal as _;
use super::work_publication::workspace::{commit_effect, WorkspaceEffect};
use super::work_schema;
use super::workspaces::{
    read_workspace, scoped_claim_filter, shard_ids, workspace_replacement_fields,
};

pub(super) mod orphan;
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
        if limit == 0
            || limit > MAX_PAGE_SIZE
            || after.is_some_and(|key| !scope.accepts_cursor(key))
        {
            return Err(SandboxStoreError::InvalidPage);
        }
        if scope.protocol != PROTOCOL_VERSION {
            return Err(SandboxStoreError::Conflict);
        }
        if scope.buckets.is_empty() {
            return Ok(DuePage {
                candidates: Vec::new(),
                next: None,
            });
        }
        let mut filter = work_schema::query(doc! {
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "shard_id": { "$in": shard_ids(scope) },
            "work_pending": true,
            "work_ready_at": { "$lte": now },
            "$and": [
                {"$or": [
                    { "work_lease_expires_at": Bson::Null },
                    { "work_lease_expires_at": { "$lte": now } },
                ]},
                {"$or": [
                    {"status": "preparing", "op_lease.op_kind": "create_workspace"},
                    {"status": "removing", "op_lease.op_kind": "remove_workspace"},
                    {
                        "op_lease": {"$exists": false},
                        "status": "preparing",
                        "record.work.step": "prepare",
                        "record.work.next_fence": 1_i64,
                        "record.work.attempts": 0_i64,
                        "record.work.prepare_recovery": Bson::Null,
                        "record.resolved_commit": Bson::Null,
                    },
                ]},
            ],
        });
        if let Some(key) = after {
            filter = after_workspace(filter, &key.after);
        }
        let mut rows = self
            .workspaces
            .find(filter)
            .sort(doc! { "work_ready_at": 1, "_id": 1 })
            .limit(i64::from(limit))
            .await
            .map_err(unavailable)?;
        let mut candidates = Vec::new();
        while let Some(row) = rows.try_next().await.map_err(unavailable)? {
            let workspace = read_workspace(&row)?;
            let candidate = ScopedCandidate {
                sandbox_id: workspace.sandbox_id.clone(),
                shard_id: layer2_core::sandbox_shard_id(workspace.sandbox_id.as_str()),
                id: workspace,
                placement_revision: scope.placement_revision,
            };
            if !scope.accepts(&candidate) {
                return Err(SandboxStoreError::Corrupt(
                    "Workspace discovery returned another shard".into(),
                ));
            }
            candidates.push(candidate);
        }
        let next = candidates
            .last()
            .filter(|_| candidates.len() == usize::from(limit))
            .map(|row| ScopedCursor {
                placement_revision: scope.placement_revision,
                after: (row.id.work.ready_at.clone(), row.id.id.clone()),
            });
        Ok(DuePage { candidates, next })
    }

    async fn claim_workspace_work_in(
        &self,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<Workspace>,
        now: String,
        lease_expires_at: String,
    ) -> Result<Option<Workspace>, SandboxStoreError> {
        if scope.protocol != PROTOCOL_VERSION
            || !scope.accepts(candidate)
            || candidate.sandbox_id != candidate.id.sandbox_id
            || !candidate.id.work.is_due(&now)
        {
            return Ok(None);
        }
        let expected = &candidate.id;
        let mut claimed = expected.clone();
        claimed.work.authority_protocol =
            Some(layer2_core::sandbox::store::WorkAuthorityProtocol::RenewedV1);
        claimed
            .work
            .claim(
                scope.member_instance_id.to_owned(),
                &now,
                lease_expires_at.clone(),
            )
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        claimed.revision = expected
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        let filter = scoped_claim_filter(scope, candidate, &lease_expires_at)?;
        let update = super::work_lease_update::acquisition(workspace_replacement_fields(&claimed)?);
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        match self
            .apply_scoped_workspace_claim(candidate, filter, update, &mut session)
            .await
        {
            Ok(Some(workspace)) => match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(Some(workspace)),
                CommitOutcome::Retry(_) => Ok(None),
                CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
                    Err(unavailable(error))
                }
            },
            result => {
                let _ = session.abort_guarded().await;
                result
            }
        }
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
        super::work_lease_parent::grant(self, claimed, requested_until, false)
            .await
            .map(|grant| grant.map(|grant| grant.expires_at))
    }

    async fn renew_workspace_authority(
        &self,
        claimed: &layer2_core::sandbox::Workspace,
        _now: &str,
        requested_until: &str,
    ) -> Result<Option<layer2_core::sandbox::store::WorkLeaseGrant>, SandboxStoreError> {
        let grant = super::work_lease_parent::grant(self, claimed, requested_until, true).await?;
        if grant.is_some()
            && !super::workspace_admission::commit::renew_workspace_operation(self, claimed).await?
        {
            return Ok(None);
        }
        Ok(grant)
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
            if !workspace.work.is_due(&now) {
                return Ok(None);
            }
            let original = workspace.clone();
            if self.renewable_work {
                workspace.work.authority_protocol =
                    Some(layer2_core::sandbox::store::WorkAuthorityProtocol::RenewedV1);
            }
            let expected = workspace.revision;
            workspace
                .work
                .claim(holder.to_string(), &now, lease_expires_at.clone())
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
                        || stored.work.step != workspace.work.step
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

impl MongoSandboxStore {
    async fn apply_scoped_workspace_claim(
        &self,
        candidate: &ScopedCandidate<Workspace>,
        filter: Document,
        update: Vec<Document>,
        session: &mut mongodb::ClientSession,
    ) -> Result<Option<Workspace>, SandboxStoreError> {
        let workspace = &candidate.id;
        let parent_filter = doc! {
            "_id": candidate.sandbox_id.as_str(),
            "shard_id": i32::from(candidate.shard_id),
            "owner": workspace.owner.as_str(),
            "ledger_maintenance": { "$exists": false },
        };
        let Some(document) = self
            .sandboxes
            .find_one(parent_filter.clone())
            .session(&mut *session)
            .await
            .map_err(unavailable)?
        else {
            return Ok(None);
        };
        let parent = read_sandbox(&document)?;
        if parent.owner != workspace.owner
            || parent.retirement_archive_pending()
            || parent.lifecycle.checkpoint_capture.is_some()
            || (parent.defers_lifecycle_workspace(workspace)
                && !workspace.profile_bootstrap_is_ready(&parent))
            || parent.status == layer2_core::sandbox::SandboxStatus::Rotating
        {
            return Ok(None);
        }
        let revision = signed(parent.revision, "Workspace parent revision")
            .map_err(SandboxStoreError::Corrupt)?;
        let locked = self
            .sandboxes
            .update_one(
                doc! {"$and": [parent_filter, {
                    "revision": revision,
                    "$expr": {"$eq":["$shard_id", i32::from(candidate.shard_id)]},
                }]},
                doc! {"$inc": {"runtime_writer_claim_fence": 1_i64}},
            )
            .session(&mut *session)
            .await;
        match locked {
            Ok(result) if result.matched_count == 1 => {}
            Ok(_) => return Ok(None),
            Err(error) if super::sandbox_mongo::is_transient(&error) => return Ok(None),
            Err(error) => return Err(unavailable(error)),
        }
        work_schema::floor::retain(self, session)
            .await
            .map_err(unavailable)?;
        match self
            .workspaces
            .find_one_and_update(filter, update)
            .return_document(ReturnDocument::After)
            .session(&mut *session)
            .await
        {
            Ok(Some(row)) => {
                let claimed = read_workspace(&row)?;
                use super::workspace_admission::ApplyError;
                match super::work_publication::workspace::claim_operation(self, session, &claimed)
                    .await
                {
                    Ok(applied) => Ok(applied.then_some(claimed)),
                    Err(ApplyError::Domain(error)) => Err(error),
                    Err(ApplyError::Driver(error) | ApplyError::Retry(error))
                        if super::sandbox_mongo::is_transient(&error) =>
                    {
                        Ok(None)
                    }
                    Err(ApplyError::Driver(error) | ApplyError::Retry(error)) => {
                        Err(unavailable(error))
                    }
                }
            }
            Ok(None) => Ok(None),
            Err(error) if super::sandbox_mongo::is_transient(&error) => Ok(None),
            Err(error) => Err(unavailable(error)),
        }
    }
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

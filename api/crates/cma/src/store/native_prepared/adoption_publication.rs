//! Commits receipt-qualified parent and child readiness together.
use super::{
    claimed_with_workspace_fence, create_corrupt, create_guarded_error, prepared_create_lineage,
    unavailable,
};
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::sandbox::worker::native_create::{ColdCreateReceipt, PreparedCreateReceipt};
use crate::store::agent_admission::helper_error::HelperError;
use crate::store::sandbox_admission::atomic_create::{
    create_publication_at, matches_prepared_workspace, matches_unpublished_prepared_agent,
    read_prepared_publication_agent, settle_create_guard, settle_create_work,
    CREATE_PUBLICATION_AT,
};
use crate::store::sandbox_mongo::{
    commit_transaction, confirm_precommit_abort, is_transaction_write_conflict,
    start_transaction_with_phase, transient_retry_delay, CommitOutcome, MongoSandboxStore,
    WorkFenceAbort,
};
use crate::store::sandbox_transactions::ApplyError;
use crate::store::transaction_terminal::GuardedTerminal as _;
use crate::store::MongoSandboxCredentialStore;

#[path = "adoption_settlement.rs"]
mod settlement;
use cma_am_mongo_primitives::guarded::lifecycle_admission_filter;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{
    AgentOrigin, AgentStatus, Sandbox, SandboxCredentialAuthority, SandboxEventKind, SandboxStatus,
    SandboxStoreError, Workspace, WorkspaceStatus, WorktreeStatus,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

impl MongoSandboxStore {
    pub(crate) async fn commit_cold_create(
        &self,
        ctx: &OperationContext,
        custody: &MongoSandboxCredentialStore,
        receipt: ColdCreateReceipt,
        at: &str,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        if ctx.lease.op_kind != MajorOpKind::ProvisionSandbox
            || receipt.bootstrap.authority_fence != ctx.lease.op_fence
            || receipt.bootstrap.receipt.rt_op_id
                != ctx.keys().supervisor_operation_key("bootstrap").as_str()
        {
            return Err(SandboxStoreError::Conflict);
        }
        let committed_at = create_publication_at(self, ctx, at).await?;
        let at = committed_at.as_str();
        let workspace = receipt.ready_workspace(at)?;
        self.commit_create_success(
            ctx,
            custody,
            &receipt.parent,
            &receipt.credential,
            CreateSuccessLineage::Cold(&workspace, &receipt.bootstrap),
            at,
        )
        .await
    }

    pub(crate) async fn commit_prepared_create(
        &self,
        ctx: &OperationContext,
        custody: &MongoSandboxCredentialStore,
        receipt: PreparedCreateReceipt,
        at: &str,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        if ctx.lease.op_kind != MajorOpKind::ClaimPreparedSandbox
            || receipt.resources.authority_fence != ctx.lease.op_fence
            || receipt.resources.receipt.rt_op_id
                != ctx
                    .keys()
                    .supervisor_operation_key("prepare_agent_resources")
                    .as_str()
        {
            return Err(SandboxStoreError::Conflict);
        }
        let committed_at = create_publication_at(self, ctx, at).await?;
        self.commit_create_success(
            ctx,
            custody,
            &receipt.parent,
            &receipt.credential,
            CreateSuccessLineage::Prepared(&receipt),
            &committed_at,
        )
        .await
    }

    async fn commit_create_success(
        &self,
        ctx: &OperationContext,
        custody: &MongoSandboxCredentialStore,
        parent: &Sandbox,
        credential: &SandboxCredentialAuthority,
        lineage: CreateSuccessLineage<'_>,
        at: &str,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        if ctx.sandbox_id != parent.id
            || ctx.lease.phase != OpExecPhase::Executing
            || parent.status != SandboxStatus::Provisioning
            || credential.generation != 1
        {
            return Err(SandboxStoreError::Conflict);
        }
        let mut active = parent.clone();
        active.credential.current = Some(credential.clone());
        active.credential.delivered = true;
        active.credential.key_generation = 1;
        settle_create_work(&mut active, at);
        // The numbered create's terminal write publishes a single successor.
        active.status = SandboxStatus::Active;
        active.revision = active
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        active.updated_at = at.to_owned();
        active.failure = None;
        active
            .validate()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let mut fields = crate::store::sandboxes::sandbox_replacement_fields(&active)?;
        fields.insert(CREATE_PUBLICATION_AT, at);
        let phases = self.sandbox_phases("provisioning");
        let write = phases.prepare_phase_c(ctx, doc! {"$set": fields}, lineage.receipt()?)?;
        const MAX_ATTEMPTS: usize = 3;
        for attempt in 1..=MAX_ATTEMPTS {
            let mut session = self.client.start_session().await.map_err(unavailable)?;
            if let Err(failure) =
                start_transaction_with_phase(&mut session, WorkFenceAbort::ConfirmWriteConflict)
                    .await
            {
                if failure.confirmed_fence_abort
                    && retry_create_publication(ctx, attempt, MAX_ATTEMPTS).await
                {
                    continue;
                }
                return Err(unavailable(failure.error));
            }
            let result = async {
                let stored = self
                    .sandboxes
                    .find_one(doc! {"_id": parent.id.as_str()})
                    .session(&mut session)
                    .await
                    .map_err(ApplyError::Driver)?;
                let result = phases
                    .publish_terminal_in_session(&write, &mut session)
                    .await?;
                if result != Confirmed::Applied(()) {
                    return Ok(result);
                }
                let stored = stored.ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
                let current =
                    crate::store::sandboxes::read_sandbox(&stored).map_err(ApplyError::Domain)?;
                let mut snapshot = current.clone();
                snapshot.hydrate_operation_lease(parent.operation_lease().cloned());
                if &snapshot != parent {
                    return Err(ApplyError::Domain(SandboxStoreError::Conflict));
                }
                let mut events = match lineage {
                    CreateSuccessLineage::Cold(workspace, _) => {
                        let mut events = self
                            .publish_cold_workspace(&mut session, &stored, workspace)
                            .await?;
                        events.extend(
                            super::super::admission::publish_additional_workspaces(
                                self,
                                &mut session,
                                &stored,
                                parent,
                                ctx,
                                at,
                            )
                            .await?,
                        );
                        events
                    }
                    CreateSuccessLineage::Prepared(receipt) => {
                        self.publish_prepared_children(&mut session, ctx, receipt, at)
                            .await?
                    }
                };
                settle_create_guard(self, &mut session, custody, parent, ctx, credential).await?;
                crate::store::fresh_machine_origin::activate(
                    self,
                    &snapshot,
                    &active,
                    &ctx.lease,
                    &mut session,
                )
                .await?;
                events.push(SandboxEventKind::StatusChanged {
                    from: SandboxStatus::Provisioning,
                    to: SandboxStatus::Active,
                });
                for kind in events {
                    let event = crate::store::sandbox_events::append_in_transaction(
                        self,
                        &mut session,
                        &parent.id,
                        at.to_owned(),
                        kind,
                    )
                    .await?;
                    crate::store::sandbox_usage::lifecycle_event(
                        self,
                        &mut session,
                        &event,
                        Some(parent.revision),
                    )
                    .await?;
                }
                Ok(result)
            }
            .await;
            match result {
                Ok(Confirmed::Applied(())) => {}
                Err(ApplyError::Driver(error)) if is_transaction_write_conflict(&error) => {
                    if confirm_precommit_abort(&mut session).await
                        && retry_create_publication(ctx, attempt, MAX_ATTEMPTS).await
                    {
                        continue;
                    }
                    return Err(unavailable(error));
                }
                other => {
                    session.abort_guarded().await.map_err(unavailable)?;
                    return other.map_err(|err| match err {
                        ApplyError::Domain(error) => error,
                        ApplyError::Driver(error) => unavailable(error),
                    });
                }
            }
            let result = match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Confirmed::Applied(()),
                CommitOutcome::Unknown(error) => {
                    phases
                        .confirm_terminal_commit(&session, &write, error)
                        .await?
                }
                CommitOutcome::Retry(error) if is_transaction_write_conflict(&error) => {
                    if retry_create_publication(ctx, attempt, MAX_ATTEMPTS).await {
                        continue;
                    }
                    return Err(unavailable(error));
                }
                CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                    return Err(unavailable(error))
                }
            };
            if matches!(result, Confirmed::Applied(()) | Confirmed::Replayed(())) {
                self.sandbox_admitted.notify_one();
                if matches!(lineage, CreateSuccessLineage::Prepared(_)) {
                    self.agent_admitted.notify_one();
                    self.notify_agent_command_admitted();
                }
            }
            return Ok(result);
        }
        unreachable!("the last publication attempt returns its result")
    }
}

async fn retry_create_publication(ctx: &OperationContext, attempt: usize, max: usize) -> bool {
    if attempt >= max {
        return false;
    }
    let delay = transient_retry_delay(attempt);
    let deadline = ctx.lease.deadline_at_ms.min(ctx.lease.lease_until_ms);
    let now = || mongodb::bson::DateTime::now().timestamp_millis();
    if now().saturating_add(delay.as_millis() as i64) >= deadline {
        return false;
    }
    tokio::time::sleep(delay).await;
    if now() >= deadline {
        return false;
    }
    tracing::debug!(
        op_kind = ?ctx.lease.op_kind,
        op_fence = ctx.lease.op_fence,
        attempt,
        "Retrying Create Phase C after a confirmed write conflict"
    );
    true
}

enum CreateSuccessLineage<'a> {
    Cold(
        &'a Workspace,
        &'a layer3_adapter::wire::v4::BootstrapRuntimeResponse,
    ),
    Prepared(&'a PreparedCreateReceipt),
}

impl CreateSuccessLineage<'_> {
    fn receipt(&self) -> Result<mongodb::bson::Document, SandboxStoreError> {
        #[derive(serde::Serialize)]
        struct ColdResult<'a> {
            workspace: &'a Workspace,
            bootstrap: &'a layer3_adapter::wire::v4::BootstrapRuntimeResponse,
        }

        match self {
            Self::Cold(workspace, bootstrap) => mongodb::bson::serialize_to_document(&ColdResult {
                workspace,
                bootstrap,
            }),
            Self::Prepared(receipt) => mongodb::bson::serialize_to_document(&receipt.resources),
        }
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
    }
}

impl MongoSandboxStore {
    async fn publish_prepared_children(
        &self,
        session: &mut ClientSession,
        ctx: &OperationContext,
        completed: &PreparedCreateReceipt,
        at: &str,
    ) -> Result<Vec<SandboxEventKind>, ApplyError> {
        let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
        let parent = &completed.parent;
        let (current, initialization_fence) = claimed_with_workspace_fence(self, parent, session)
            .await
            .map_err(|error| match error {
                HelperError::Driver(error) => ApplyError::Driver(error),
                other => ApplyError::Domain(other.into_store_error(unavailable)),
            })?
            .ok_or_else(conflict)?;
        if prepared_create_lineage(current).map_err(ApplyError::Domain)? != completed.lineage {
            return Err(conflict());
        }
        let reserved = &completed.lineage.reserved.workspaces[0];
        let member = &reserved.agents[0];
        let workspace_row = child_row(&self.workspaces, reserved.id.as_str(), session).await?;
        let tree_row = child_row(&self.worktrees, member.worktree_id.as_str(), session).await?;
        let agent_row = child_row(&self.agents, member.id.as_str(), session).await?;
        let mut workspace =
            crate::store::workspaces::read_workspace(&workspace_row).map_err(ApplyError::Domain)?;
        let mut tree =
            crate::store::worktrees::read_worktree(&tree_row).map_err(ApplyError::Domain)?;
        let mut agent =
            read_prepared_publication_agent(&agent_row, &completed.lineage.agent_profile)
                .map_err(ApplyError::Domain)?;
        let provider = &completed.resources.receipt;
        let conversation: &str = provider.conversation_id.0.as_ref();
        if workspace.owner != parent.owner
            || tree.owner != parent.owner
            || agent.owner != parent.owner
            || workspace.sandbox_id != parent.id
            || tree.sandbox_id != parent.id
            || agent.sandbox_id != parent.id
            || tree.workspace_id != workspace.id
            || agent.workspace_id != workspace.id
            || agent.worktree_id != tree.id
            || tree.agent_id.as_ref() != Some(&agent.id)
            || workspace.profile != completed.lineage.workspace_profile
            || !matches!(&agent.origin, AgentOrigin::Lifecycle { operation_id }
                if operation_id == &completed.lineage.ownership_operation)
            || agent.work.warm_conversation_id.as_deref() != Some(conversation)
            || member.conversation_id.as_deref() != Some(conversation)
            || workspace.resolved_commit.as_ref() != Some(&provider.resources.base_commit)
            || tree.path != provider.resources.worktree_path
            || provider.resources.branch
                != crate::sandbox::native_prepared::prepared_worktree_branch(parent.id.as_str())
            || tree.base_commit != provider.resources.base_commit
            || provider.resources.agent_id.as_str() != agent.id.as_str()
            || provider.resources.home != format!("/home/cma/.cma/agents/{}/home", agent.id)
            || provider.output_stream_id.is_nil()
        {
            return Err(conflict());
        }
        let lease: ActiveOpLease = mongodb::bson::deserialize_from_document(
            agent_row
                .get_document("op_lease")
                .map_err(|_| conflict())?
                .clone(),
        )
        .map_err(create_corrupt)?;
        if !matches_unpublished_prepared_agent(&agent, &lease) {
            return Err(conflict());
        }
        let child = workspace_row
            .get_document("op_lease")
            .map_err(create_corrupt)?;
        let child_lease: ActiveOpLease =
            mongodb::bson::deserialize_from_document(child.clone()).map_err(create_corrupt)?;
        if tree_row.get_document("op_lease").ok() != Some(child)
            || !matches_prepared_workspace(ctx, &child_lease)
        {
            return Err(conflict());
        }
        let startup = crate::store::agent_log_segments::admission::first_message::command_witness(
            self, &agent_row, &agent, session,
        )
        .await
        .map_err(create_guarded_error)?;
        if startup.pending != agent.conversation.first_message.is_some()
            || startup.pending != startup.receipt.is_some()
        {
            return Err(conflict());
        }
        workspace
            .transition(WorkspaceStatus::Ready, at.to_owned(), None)
            .map_err(create_corrupt)?;
        workspace.work.reset_schedule(at.to_owned());
        let workspace_floor =
            settlement::workspace_fence(&child_lease, initialization_fence, &mut workspace)?;
        let receiver_fence =
            settlement::agent_fence(&lease, completed.resources.authority_fence, &mut agent)?;
        tree.transition(WorktreeStatus::Ready)
            .map_err(create_corrupt)?;
        tree.branch.clone_from(&provider.resources.branch);
        agent.conversation.conversation_id = Some(conversation.to_owned());
        agent.conversation.runtime_generation = Some(ctx.runtime_generation);
        agent.work.settle(at.to_owned());
        agent.hydrate_operation_fence(receiver_fence);
        agent
            .transition(AgentStatus::Ready, at.to_owned(), None)
            .map_err(create_corrupt)?;
        let mut agent_fields =
            crate::store::agents::agent_replacement_fields(&agent).map_err(ApplyError::Domain)?;
        agent_fields.insert(
            "op_create_prepared_result",
            mongodb::bson::serialize_to_document(&completed.resources).map_err(create_corrupt)?,
        );
        let runtime = parent.runtime.as_ref().ok_or_else(conflict)?;
        let generation = agent.conversation.runtime_generation.ok_or_else(conflict)?;
        if generation == 0 || runtime.provision_generation != Some(generation) {
            return Err(conflict());
        }
        let boot_id = runtime.boot_id.as_deref().ok_or_else(conflict)?;
        let signed = |value: u64| i64::try_from(value).map_err(|_| conflict());
        agent_fields.insert(
            "runtime_attachment",
            doc! {
                "version": 1_i64,
                "runtime_id": &runtime.runtime_id,
                "provision_generation": signed(generation)?,
                "boot_id": boot_id,
                "rt_op_id": &provider.rt_op_id,
                "authority_fence": signed(completed.resources.authority_fence)?,
                "conversation_id": conversation,
                "conversation_generation": signed(generation)?,
                "stream_id": provider.output_stream_id.to_string(),
            },
        );
        let mut workspace_fields =
            crate::store::workspaces::workspace_replacement_fields(&workspace)
                .map_err(ApplyError::Domain)?;
        let mut worktree_fields = crate::store::worktrees::worktree_replacement_fields(&tree)
            .map_err(ApplyError::Domain)?;
        if workspace_floor > child_lease.op_fence {
            // Keep the original CreateWorkspace effect identity on the settled pair.
            let floor = signed(workspace_floor)?;
            let origin = signed(child_lease.originating_fence())?;
            for fields in [&mut workspace_fields, &mut worktree_fields] {
                fields.insert("op_lease.admitted_fence", origin);
                fields.insert("op_lease.op_fence", floor);
            }
        }
        for (collection, row, fence, status, fields) in [
            (
                &self.workspaces,
                &workspace_row,
                child_lease.op_fence,
                "preparing",
                workspace_fields,
            ),
            (
                &self.worktrees,
                &tree_row,
                child_lease.op_fence,
                "creating",
                worktree_fields,
            ),
            (
                &self.agents,
                &agent_row,
                lease.op_fence,
                "starting",
                agent_fields,
            ),
        ] {
            let id = row.get_str("_id").map_err(create_corrupt)?;
            let revision = row.get_i64("revision").map_err(create_corrupt)?;
            let mut identity = doc! {"revision": revision, "owner": parent.owner.as_str(), "sandbox_id": parent.id.as_str()};
            identity.insert(
                "op_lease",
                row.get_document("op_lease").map_err(create_corrupt)?,
            );
            let filter = lifecycle_admission_filter(id, Some(fence), status, identity)
                .map_err(create_guarded_error)?;
            let updated = collection
                .update_one(filter, doc! {"$set": fields})
                .comment("lifecycle.transition")
                .session(&mut *session)
                .await
                .map_err(ApplyError::Driver)?;
            if updated.matched_count != 1 {
                return Err(conflict());
            }
        }
        if let Some(first) = startup.receipt {
            self.release_startup(
                session,
                &agent.id,
                &first.envelope.command_id,
                lease.op_fence,
            )
            .await
            .map_err(|error| match error {
                crate::store::agent_commands::ApplyError::Driver(error) => {
                    ApplyError::Driver(error)
                }
                crate::store::agent_commands::ApplyError::Domain(_) => conflict(),
            })?;
        }
        settlement::settle_agent(self, session, &agent, &agent_row, &lease, receiver_fence).await?;
        Ok(vec![
            SandboxEventKind::WorkspaceReady {
                workspace_id: workspace.id,
                resolved_commit: provider.resources.base_commit.clone(),
            },
            SandboxEventKind::AgentStatusChanged {
                agent_id: agent.id,
                from: AgentStatus::Starting,
                to: AgentStatus::Ready,
            },
        ])
    }
}

async fn child_row(
    collection: &Collection<Document>,
    id: &str,
    session: &mut ClientSession,
) -> Result<Document, ApplyError> {
    collection
        .find_one(doc! {"_id": id})
        .session(session)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))
}

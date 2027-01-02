//! Publish the adopted hierarchy and release the original held command.
use super::super::{
    claimed_with_workspace_fence, create_corrupt, create_guarded_error, prepared_create_lineage,
    unavailable,
};
use super::settlement;
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::sandbox::worker::native_create::PreparedCreateReceipt;
use crate::store::agent_admission::helper_error::HelperError;
use crate::store::sandbox_admission::atomic_create::{
    matches_prepared_workspace, matches_unpublished_prepared_agent, read_prepared_publication_agent,
};
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::sandbox_transactions::ApplyError;
use cma_am_mongo_primitives::guarded::{lifecycle_admission_filter, TransitionOutcome};
use cma_operation_runner::fenced_timeout::prepared_child_publication_rules::{
    prepared_attachment, PreparedAttachmentInput,
};
use cma_operation_runner::fenced_timeout::prepared_store_postimage_rules::{
    prepared_child_graph_matches, prepared_child_resources_match, prepared_ready_sequence,
    prepared_startup_receipt, PreparedChildProvider, PreparedChildResources, PreparedChildRows,
    PreparedStartupSource,
};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::{
    prepared_lineage_matches, AgentLogEntry, AgentLogKind, AgentOrigin, AgentStatus,
    SandboxEventKind, SandboxStoreError, WorkspaceStatus, WorktreeStatus,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

impl MongoSandboxStore {
    pub(super) async fn publish_prepared_children(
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
        let held = prepared_create_lineage(current).map_err(ApplyError::Domain)?;
        if !prepared_lineage_matches(completed.lineage.retained(), Some(held.retained())) {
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
        if !prepared_child_graph_matches(
            parent.owner.as_str(),
            parent.id.as_str(),
            PreparedChildRows {
                workspace_id: workspace.id.as_str(),
                workspace_owner: workspace.owner.as_str(),
                workspace_sandbox: workspace.sandbox_id.as_str(),
                worktree_id: tree.id.as_str(),
                worktree_owner: tree.owner.as_str(),
                worktree_sandbox: tree.sandbox_id.as_str(),
                worktree_workspace: tree.workspace_id.as_str(),
                worktree_agent: tree.agent_id.as_ref().map(|id| id.as_str()),
                agent_id: agent.id.as_str(),
                agent_owner: agent.owner.as_str(),
                agent_sandbox: agent.sandbox_id.as_str(),
                agent_workspace: agent.workspace_id.as_str(),
                agent_worktree: agent.worktree_id.as_str(),
            },
        ) || workspace.profile != completed.lineage.workspace_profile
            || !matches!(&agent.origin, AgentOrigin::Lifecycle { operation_id }
                if operation_id == &completed.lineage.ownership_operation)
        {
            return Err(conflict());
        }
        let branch = crate::sandbox::native_prepared::prepared_worktree_branch(parent.id.as_str());
        let home = format!("/home/cma/.cma/agents/{}/home", agent.id);
        if !prepared_child_resources_match(
            PreparedChildResources {
                agent: agent.id.as_str(),
                conversation: agent.work.warm_conversation_id.as_deref(),
                reservation_conversation: member.conversation_id.as_deref(),
                workspace_commit: workspace.resolved_commit.as_deref(),
                tree_commit: &tree.base_commit,
                tree_path: &tree.path,
                branch: &branch,
                home: &home,
            },
            PreparedChildProvider {
                agent: provider.resources.agent_id.as_str(),
                conversation,
                commit: &provider.resources.base_commit,
                path: &provider.resources.worktree_path,
                branch: &provider.resources.branch,
                home: &provider.resources.home,
                stream: provider.output_stream_id.as_u128(),
            },
        ) {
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
        let first = prepared_startup_receipt(
            PreparedStartupSource::Publication(agent.conversation.first_message.as_ref()),
            startup.pending,
            startup.receipt,
        )
        .ok_or_else(conflict)?;
        workspace
            .transition(WorkspaceStatus::Ready, at.to_owned(), None)
            .map_err(create_corrupt)?;
        workspace.work.reset_schedule(at.to_owned());
        let workspace_floor =
            settlement::workspace_fence(&child_lease, initialization_fence, &mut workspace)?;
        let previous_agent = agent.clone();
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
        let sequence =
            prepared_ready_sequence(previous_agent.conversation.last_seq).ok_or_else(conflict)?;
        let logs = [
            AgentLogEntry {
                agent_id: agent.id.clone(),
                seq: sequence.opened,
                appended_at: at.to_owned(),
                kind: AgentLogKind::ConversationOpened {
                    conversation_id: conversation.to_owned(),
                    runtime_generation: ctx.runtime_generation,
                },
            },
            AgentLogEntry {
                agent_id: agent.id.clone(),
                seq: sequence.ready,
                appended_at: at.to_owned(),
                kind: AgentLogKind::StatusChanged {
                    from: AgentStatus::Starting,
                    to: AgentStatus::Ready,
                },
            },
        ];
        agent.conversation.last_seq = sequence.ready;
        let mut agent_fields =
            crate::store::agents::agent_replacement_fields(&agent).map_err(ApplyError::Domain)?;
        agent_fields.insert(
            "op_create_prepared_result",
            mongodb::bson::serialize_to_document(&completed.resources).map_err(create_corrupt)?,
        );
        let attachment = prepared_attachment(
            parent
                .runtime
                .as_ref()
                .map(|runtime| PreparedAttachmentInput {
                    runtime: &runtime.runtime_id,
                    bound_generation: runtime.provision_generation,
                    boot: runtime.boot_id.as_deref(),
                    operation: &provider.rt_op_id,
                    authority: completed.resources.authority_fence,
                    conversation,
                    stream: &provider.output_stream_id,
                }),
            agent.conversation.runtime_generation,
        )
        .ok_or_else(conflict)?;
        agent_fields.insert(
            "runtime_attachment",
            doc! {
                "version": 1_i64,
                "runtime_id": attachment.runtime,
                "provision_generation": attachment.generation,
                "boot_id": attachment.boot,
                "rt_op_id": attachment.operation,
                "authority_fence": attachment.authority,
                "conversation_id": attachment.conversation,
                "conversation_generation": attachment.generation,
                "stream_id": attachment.stream.to_string(),
            },
        );
        let signed = |value: u64| i64::try_from(value).map_err(|_| conflict());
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
        let agent_filter = lifecycle_admission_filter(
            agent.id.as_str(),
            Some(lease.op_fence),
            "starting",
            doc! {
                "revision": agent_row.get_i64("revision").map_err(create_corrupt)?,
                "owner": parent.owner.as_str(),
                "sandbox_id": parent.id.as_str(),
                "op_lease": agent_row.get_document("op_lease").map_err(create_corrupt)?,
            },
        )
        .map_err(create_guarded_error)?;
        let publication = crate::store::agent_worker_transaction::segmented::write_startup_legacy(
            self,
            session,
            &previous_agent,
            &agent,
            &logs,
            agent_fields,
            agent_filter,
        )
        .await
        .map_err(create_guarded_error)?;
        if publication != TransitionOutcome::Applied {
            return Err(conflict());
        }
        if let Some(first) = first {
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

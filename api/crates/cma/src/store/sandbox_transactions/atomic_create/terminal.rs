//! Atomically publish the qualified create rollback and its child outcomes.
use super::{
    cold_home_dispatch, create_publication_at, create_slot_release, matches_prepared_agent,
    matches_prepared_workspace, record_create_rollback_debts, settle_create_work,
    CREATE_PUBLICATION_AT, HOME_DISPATCH,
};
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, QuiescenceProof, RollbackCause,
};
use crate::sandbox::worker::native_create::{CreateRollbackReceipt, CreateStartup};
use crate::store::sandbox_mongo::{
    commit_transaction, start_transaction, CommitOutcome, MongoSandboxStore,
};
use crate::store::sandbox_transactions::ApplyError;
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_am_mongo_primitives::guarded::{
    check_fence, lifecycle_admission_filter, transition_with_fence_where, FenceCheck,
    GuardedWriteError, TransitionOutcome,
};
use layer2_core::sandbox::agent_io::{CommandFailure, CommandFailureCode};
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::{
    AgentOrigin, AgentStatus, Sandbox, SandboxOrigin, SandboxStatus, SandboxStoreError,
    TypedFailure, WorkspaceStatus, WorktreeStatus,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

#[path = "terminal/replay.rs"]
mod replay;

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

/// Lock the same owner admission row before publishing a create slot release.
async fn guard_rollback_snapshot(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    parent: &Sandbox,
) -> Result<Document, ApplyError> {
    let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
    let row = store
        .sandboxes
        .find_one(doc! {"_id": parent.id.as_str()})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or_else(conflict)?;
    if replay::status(&row).map_err(ApplyError::Domain)? == SandboxStatus::Provisioning {
        let current = crate::store::sandboxes::read_sandbox(&row).map_err(ApplyError::Domain)?;
        if current.owner != parent.owner
            || current.origin != parent.origin
            || current.revision != parent.revision
            || current.runtime != parent.runtime
            || current.lifecycle.home != parent.lifecycle.home
        {
            return Err(conflict());
        }
        let owner = store
            .sandbox_admissions
            .update_one(
                doc! {"_id": parent.owner.as_str()},
                doc! {"$inc": {"fence": 1_i64}},
            )
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        if owner.matched_count != 1 {
            return Err(conflict());
        }
    } else {
        crate::store::work_schema::sandbox_operation_lease(&row).map_err(ApplyError::Domain)?;
        crate::store::work_schema::sandbox_terminal_receipt_fence(&row)
            .map_err(ApplyError::Domain)?;
    }

    Ok(row)
}

impl CreateStartup {
    fn agent_guard(&self, parent: &Sandbox) -> Result<Document, ApplyError> {
        let agent = &self.agent;
        if agent.sandbox_id != parent.id
            || agent.owner != parent.owner
            || !matches!((&parent.origin, &agent.origin),
                (SandboxOrigin::Lifecycle { operation_id: parent },
                    AgentOrigin::Lifecycle { operation_id: agent }) if parent == agent)
            || agent.status != AgentStatus::Starting
            || !matches_prepared_agent(agent, &self.lease)
            || self
                .receipt
                .as_ref()
                .is_some_and(|receipt| receipt.envelope.agent_id != agent.id)
            || (self.receipt.is_none() && self.hold.is_some())
        {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        mongodb::bson::serialize_to_document(&self.lease)
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))
    }
}

impl MongoSandboxStore {
    /// Commit rollback only after a qualified provider absence proof.
    pub(super) async fn commit_create_rollback_once(
        &self,
        ctx: &OperationContext,
        proof: QuiescenceProof,
        cause: RollbackCause,
        receipt: CreateRollbackReceipt,
        at: &str,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let CreateRollbackReceipt {
            parent,
            startup,
            observed_home,
            detached_home,
            claim_cleanup,
        } = receipt;
        let parent = &parent;
        if ctx.sandbox_id != parent.id || parent.status != SandboxStatus::Provisioning {
            return Err(SandboxStoreError::Conflict);
        }
        if (ctx.lease.op_kind == MajorOpKind::ClaimPreparedSandbox) != startup.is_some() {
            return Err(SandboxStoreError::Conflict);
        }
        let committed_at = create_publication_at(self, ctx, at).await?;
        let at = committed_at.as_str();
        let mut failed = parent.clone();
        replay::bind_rollback_home(
            &mut failed,
            ctx.lease.op_kind,
            observed_home,
            detached_home.as_ref(),
            claim_cleanup.as_ref(),
        )?;
        failed.runtime = None;
        settle_create_work(&mut failed, at);
        let (class, detail) = match cause {
            RollbackCause::Deadline => (
                "sandbox_create_timeout",
                "Sandbox creation did not complete",
            ),
            RollbackCause::EffectRefused => (
                "sandbox_create_refused",
                "Sandbox creation did not complete",
            ),
            RollbackCause::CreateCredentialExpiry => (
                "terminal_security",
                "The managed Sandbox credential expires within the safety margin",
            ),
        };
        let failure = layer2_core::sandbox::TypedFailure {
            class: class.into(),
            detail: detail.into(),
        };
        failed
            .transition(SandboxStatus::Failed, at.to_owned(), Some(failure.clone()))
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        failed
            .validate()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let mut fields = crate::store::sandboxes::sandbox_replacement_fields(&failed)?;
        fields.extend(commit_error(create_slot_release(ctx))?);
        fields.insert(CREATE_PUBLICATION_AT, at);
        if failed.lifecycle.home.is_none() {
            fields.insert("op_create_no_home", true);
        }
        let command_failure = CommandFailure {
            at: at.into(),
            code: CommandFailureCode::RuntimeUnavailable,
        };
        let startup_result = startup
            .as_ref()
            .map(|startup| {
                mongodb::bson::serialize_to_document(&StartupFailureReceipt {
                    startup,
                    failure: &command_failure,
                })
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
            })
            .transpose()?
            .unwrap_or_default();
        let phases = self.sandbox_phases("provisioning");
        // The receipt digest covers the canonical set-only publication, so an
        // identical replay of a terminal settled before retry cleanup still
        // matches it. Settled work then drops the transient retry schedule;
        // the durable lease, terminal digest, cause and proof remain.
        #[cfg(test)]
        let canonical = (doc! {"$set": fields.clone()}, startup_result.clone());
        let mut write =
            phases.prepare_phase_r(ctx, proof, cause, doc! {"$set": fields}, startup_result)?;
        write.unset_after_digest(doc! { "op_retry_at_ms": "", "op_attempt": "" });
        write.replace_replay(replay::predicate(write.replay().clone()));
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        if let Some(settled) = replay::settled(
            self,
            &mut session,
            ctx,
            write.replay(),
            claim_cleanup.as_ref(),
        )
        .await?
        {
            if matches!(settled, Confirmed::Applied(()) | Confirmed::Replayed(())) {
                self.notify_outbox_committed(&parent.id);
            }
            return Ok(settled);
        }
        start_transaction(&mut session).await.map_err(unavailable)?;
        let result = async {
            let fence = check_fence(
                &self.sandboxes,
                &mut session,
                parent.id.as_str(),
                ctx.lease.op_fence,
            )
            .await
            .map_err(|error| match error {
                GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
                GuardedWriteError::Invalid(message) => {
                    ApplyError::Domain(SandboxStoreError::Corrupt(message))
                }
            })?;
            match fence {
                FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
                FenceCheck::Superseded => return Ok(Confirmed::Superseded),
                FenceCheck::Current => {}
            }
            let persisted = guard_rollback_snapshot(self, &mut session, parent).await?;
            let _ = replay::validate_cleanup(&persisted, ctx.lease.op_kind, claim_cleanup.as_ref())
                .map_err(ApplyError::Domain)?;
            let result = phases
                .publish_terminal_in_session(&write, &mut session)
                .await?;
            if result == Confirmed::Replayed(()) {
                return replay::confirm_replay(&persisted, &ctx.lease, claim_cleanup.as_ref())
                    .map_err(ApplyError::Domain);
            }
            if result != Confirmed::Applied(()) {
                return Ok(result);
            }
            #[cfg(test)]
            crate::sandbox::worker::native_create::SettledCreateRollbackDigest::record(
                &parent.id, &canonical, &persisted,
            );
            replay::verify_rollback_home(&persisted, parent, &failed, ctx, detached_home.as_ref())
                .map_err(ApplyError::Domain)?;
            let startup = match ctx.lease.op_kind {
                MajorOpKind::ProvisionSandbox => {
                    self.cold_rollback_startup(&mut session, &persisted, parent)
                        .await?
                }
                _ => startup,
            };
            if let Some(startup) = startup.as_ref() {
                fail_create_startup(
                    self,
                    &mut session,
                    parent,
                    ctx,
                    startup,
                    &failure,
                    &command_failure,
                )
                .await?;
            }
            record_create_rollback_debts(
                self,
                &mut session,
                &failed,
                ctx,
                mongodb::bson::DateTime::now().timestamp_millis(),
            )
            .await?;
            let event = crate::store::sandbox_events::append_in_transaction(
                self,
                &mut session,
                &parent.id,
                at.to_owned(),
                layer2_core::sandbox::SandboxEventKind::Failed { failure },
            )
            .await?;
            crate::store::sandbox_usage::lifecycle_event(
                self,
                &mut session,
                &event,
                Some(parent.revision),
            )
            .await?;
            Ok(result)
        }
        .await;
        if !matches!(result, Ok(Confirmed::Applied(()))) {
            session.abort_guarded().await.map_err(unavailable)?;
            let outcome = commit_error(result)?;
            if matches!(outcome, Confirmed::Replayed(())) {
                self.notify_outbox_committed(&parent.id);
            }
            return Ok(outcome);
        }
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => {
                self.notify_outbox_committed(&parent.id);
                Ok(Confirmed::Applied(()))
            }
            CommitOutcome::Unknown(error) => {
                let confirmed = replay::confirm_unknown(
                    self,
                    &session,
                    &ctx.lease,
                    write.replay(),
                    claim_cleanup.as_ref(),
                    error,
                )
                .await?;
                if matches!(confirmed, Confirmed::Applied(()) | Confirmed::Replayed(())) {
                    self.notify_outbox_committed(&parent.id);
                }
                Ok(confirmed)
            }
            CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => Err(unavailable(error)),
        }
    }
}

fn commit_error<T>(result: Result<T, ApplyError>) -> Result<T, SandboxStoreError> {
    result.map_err(|error| match error {
        ApplyError::Domain(error) => error,
        ApplyError::Driver(error) => unavailable(error),
    })
}

#[derive(serde::Serialize)]
struct StartupFailureReceipt<'a> {
    startup: &'a CreateStartup,
    failure: &'a CommandFailure,
}

async fn fail_create_startup(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    parent: &Sandbox,
    ctx: &OperationContext,
    startup: &CreateStartup,
    failure: &TypedFailure,
    command_failure: &CommandFailure,
) -> Result<(), ApplyError> {
    let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
    let corrupt = |error: &dyn std::fmt::Display| {
        ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
    };
    let lease = startup.agent_guard(parent)?;
    let agent = &startup.agent;
    let workspace_row =
        startup_row(&store.workspaces, agent.workspace_id.as_str(), session).await?;
    let tree_row = startup_row(&store.worktrees, agent.worktree_id.as_str(), session).await?;
    let mut workspace =
        crate::store::workspaces::read_workspace(&workspace_row).map_err(ApplyError::Domain)?;
    let mut worktree =
        crate::store::worktrees::read_worktree(&tree_row).map_err(ApplyError::Domain)?;
    let current = startup_row(&store.agents, agent.id.as_str(), session).await?;
    if workspace.sandbox_id != parent.id
        || workspace.owner != parent.owner
        || worktree.sandbox_id != parent.id
        || worktree.workspace_id != workspace.id
        || worktree.owner != parent.owner
        || worktree.agent_id.as_ref() != Some(&agent.id)
        || current.get_document("op_lease").ok() != Some(&lease)
        || &crate::store::agents::read_agent(&current).map_err(ApplyError::Domain)? != agent
    {
        return Err(conflict());
    }
    let child_lease = workspace_row
        .get_document("op_lease")
        .map_err(|error| corrupt(&error))?;
    let child_authority: layer2_core::sandbox::lifecycle::ActiveOpLease =
        mongodb::bson::deserialize_from_document(child_lease.clone())
            .map_err(|error| corrupt(&error))?;
    // Prepared adoption fenced the entire reserved set. Ordinary Agent
    // admission creates its Worktree without a numbered lease.
    let tree_fence = if ctx.lease.op_kind == MajorOpKind::ProvisionSandbox {
        let original = crate::store::workspace_admission::commit::initial_workspace_lease(
            &workspace,
            &workspace.created_at,
        )
        .map_err(|_| conflict())?;
        if child_authority != original
            || !workspace.is_unclaimed_initial_prepare()
            || !matches!(
                workspace.origin,
                layer2_core::sandbox::WorkspaceOrigin::SandboxProfile { index: 0 }
            )
            || tree_row.contains_key("op_lease")
        {
            return Err(conflict());
        }
        None
    } else {
        if !matches_prepared_workspace(ctx, &child_authority)
            || tree_row.get_document("op_lease").ok() != Some(child_lease)
        {
            return Err(conflict());
        }
        Some(child_authority.op_fence)
    };
    workspace
        .transition(
            WorkspaceStatus::Failed,
            command_failure.at.clone(),
            Some(failure.clone()),
        )
        .map_err(|error| corrupt(&error))?;
    worktree
        .transition(WorktreeStatus::Failed)
        .map_err(|error| corrupt(&error))?;
    let workspace_fields = crate::store::workspaces::workspace_replacement_fields(&workspace)
        .map_err(ApplyError::Domain)?;
    let worktree_fields = crate::store::worktrees::worktree_replacement_fields(&worktree)
        .map_err(ApplyError::Domain)?;
    let mut agent = agent.clone();
    agent.work.settle(command_failure.at.clone());
    agent
        .transition(AgentStatus::Failed, command_failure.at.clone(), None)
        .map_err(|error| corrupt(&error))?;
    agent.failure = Some(failure.clone());
    let fields =
        crate::store::agents::agent_replacement_fields(&agent).map_err(ApplyError::Domain)?;
    for (collection, row, fence, status, fields) in [
        (
            &store.workspaces,
            &workspace_row,
            Some(child_authority.op_fence),
            "preparing",
            workspace_fields,
        ),
        (
            &store.worktrees,
            &tree_row,
            tree_fence,
            "creating",
            worktree_fields,
        ),
        (
            &store.agents,
            &current,
            Some(startup.lease.op_fence),
            "starting",
            fields,
        ),
    ] {
        let id = row.get_str("_id").map_err(|error| corrupt(&error))?;
        let revision = row.get_i64("revision").map_err(|error| corrupt(&error))?;
        let predicate = doc! {"revision": revision, "op_lease": row.get("op_lease").cloned().unwrap_or(mongodb::bson::Bson::Null)};
        let mutation = doc! {"$set": fields};
        let matched = if let Some(fence) = fence {
            transition_with_fence_where(collection, session, id, fence, status, predicate, mutation)
                .await
                .map_err(|error| match error {
                    GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
                    GuardedWriteError::Invalid(_) => corrupt(&error),
                })?
                == TransitionOutcome::Applied
        } else {
            let filter = lifecycle_admission_filter(id, None, status, predicate)
                .map_err(|error| corrupt(&error))?;
            collection
                .update_one(filter, mutation)
                .session(&mut *session)
                .await
                .map_err(ApplyError::Driver)?
                .matched_count
                == 1
        };
        if !matched {
            return Err(conflict());
        }
    }
    if let Some(receipt) = startup.receipt.as_ref() {
        store
            .settle_startup_failure(
                session,
                startup.lease.op_fence,
                receipt,
                startup.hold.as_deref(),
                command_failure,
            )
            .await
            .map_err(|error| match error {
                crate::store::agent_commands::ApplyError::Driver(error) => {
                    ApplyError::Driver(error)
                }
                crate::store::agent_commands::ApplyError::Domain(_) => conflict(),
            })?;
    }
    Ok(())
}

async fn startup_row(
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

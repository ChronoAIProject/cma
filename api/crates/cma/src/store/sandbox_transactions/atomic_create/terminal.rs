//! Atomically publish the qualified create rollback and its child outcomes.
use super::{
    cold_home_dispatch, create_publication_at, create_slot_release, matches_prepared_workspace,
    record_create_rollback_debts, settle_create_work, CREATE_PUBLICATION_AT, HOME_DISPATCH,
};
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, QuiescenceProof, RollbackCause,
};
use crate::sandbox::worker::native_create::{CreateRollbackReceipt, CreateStartup};
use crate::store::agent_log_segments::transaction_scope::{StoreScope, TransactionScope};
use crate::store::sandbox_mongo::{commit_transaction, CommitOutcome, MongoSandboxStore};
use crate::store::sandbox_transactions::ApplyError;
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_am_mongo_primitives::guarded::{
    transition_with_fence_where, FenceCheck, GuardedWriteError, TransitionOutcome,
};
use cma_core_store::create_rollback::terminal_parent::{
    terminal_parent_matches, terminal_parent_step, CreateRollbackParent, CreateRollbackParentStep,
    CreateRollbackSnapshot,
};
use cma_operation_runner::fenced_timeout::create_rollback_companion_rules::{
    create_failed_child, create_failed_write, create_failure_payload, CreateFailedChild,
    CreateFailedWrite,
};
use cma_operation_runner::fenced_timeout::create_rollback_completion_rules::{
    create_rollback_completion, CreateRollbackAction, CreateRollbackObservation,
};
use cma_operation_runner::fenced_timeout::create_terminal_store_rules::create_rollback_startup;
use layer2_core::sandbox::agent_io::{CommandFailure, CommandFailureCode};
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::{
    observe_prepared_home, same_prepared_home_views, PreparedHome, Sandbox, SandboxStatus,
    SandboxStoreError, TypedFailure, WorkspaceStatus, WorktreeStatus,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

#[path = "terminal/replay.rs"]
mod replay;

#[cfg(test)]
#[path = "terminal/parent_tests.rs"]
mod parent_tests;

// formal: blocked — Borrow both actual parent records and observe each original Home. | Provider collection traversal | terminal_parent_matches and same_prepared_home_views compare the original observations. | store::sandbox_admission::atomic_create::terminal::parent_tests::rollback_parent_keeps_owner_origin_revision_runtime_and_home
fn rollback_parent_matches(original: &Sandbox, current: &Sandbox) -> bool {
    let original_home = observe_prepared_home(original.lifecycle.home.as_deref());
    let current_home = observe_prepared_home(current.lifecycle.home.as_deref());
    terminal_parent_matches(
        &observe_parent(original, original_home.as_ref()),
        &observe_parent(current, current_home.as_ref()),
        |left, right| same_prepared_home_views(Some(left), Some(right)),
    )
}

// formal: no decision — Borrow the owner, persisted origin, revision, runtime and Home of the same parent.
fn observe_parent<'a, 'h>(
    parent: &'a Sandbox,
    home: Option<&'a PreparedHome<'h>>,
) -> CreateRollbackParent<'a, PreparedHome<'h>> {
    CreateRollbackParent {
        owner: parent.owner.as_str(),
        origin: parent.origin.replay_key(),
        revision: parent.revision,
        runtime: parent.runtime.as_ref(),
        home,
    }
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

/// Lock the same owner admission row before publishing a create slot release.
async fn guard_rollback_snapshot(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    parent: &Sandbox,
) -> Result<Document, ApplyError> {
    let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
    let row = scope
        .find_one(&store.sandboxes, doc! {"_id": parent.id.as_str()})
        .await
        .map_err(ApplyError::Driver)?;
    let CreateRollbackParentStep::DecodeStatus(row) =
        terminal_parent_step(CreateRollbackSnapshot::Parent(row))
    else {
        return Err(conflict());
    };
    let status = replay::status(&row).map_err(ApplyError::Domain)?;
    match terminal_parent_step(CreateRollbackSnapshot::Status { row, status }) {
        CreateRollbackParentStep::CheckProvisioningParent(row) => {
            let current =
                crate::store::sandboxes::read_sandbox(&row).map_err(ApplyError::Domain)?;
            if !rollback_parent_matches(parent, &current) {
                return Err(conflict());
            }
            let owner = scope
                .update_one(
                    &store.sandbox_admissions,
                    doc! {"_id": parent.owner.as_str()},
                    doc! {"$inc": {"fence": 1_i64}},
                )
                .await
                .map_err(ApplyError::Driver)?;
            match terminal_parent_step(CreateRollbackSnapshot::OwnerLock {
                row,
                matched: owner.matched_count,
            }) {
                CreateRollbackParentStep::Locked(row) => Ok(row),
                _ => Err(conflict()),
            }
        }
        CreateRollbackParentStep::DecodeTerminalCustody(row) => {
            crate::store::work_schema::sandbox_operation_lease(&row).map_err(ApplyError::Domain)?;
            crate::store::work_schema::sandbox_terminal_receipt_fence(&row)
                .map_err(ApplyError::Domain)?;
            Ok(row)
        }
        _ => unreachable!("decoded status selects the provisioning or terminal parent read"),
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
        let startup = create_rollback_startup(
            ctx.sandbox_id.as_str(),
            parent.id.as_str(),
            parent.status,
            ctx.lease.op_kind,
            startup,
        )
        .ok_or(SandboxStoreError::Conflict)?;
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
        let (class, detail) = create_failure_payload(cause);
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
            return self.finish_create_rollback(
                parent,
                create_rollback_completion(CreateRollbackObservation::Preflight(settled)),
            );
        }
        let mut scope = TransactionScope::start(&mut session)
            .await
            .map_err(unavailable)?;
        let result = async {
            let fence = scope
                .check_lifecycle_fence(&self.sandboxes, parent.id.as_str(), ctx.lease.op_fence)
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
            let persisted = guard_rollback_snapshot(self, &mut scope, parent).await?;
            let _ = replay::validate_cleanup(&persisted, ctx.lease.op_kind, claim_cleanup.as_ref())
                .map_err(ApplyError::Domain)?;
            let result = scope.publish_sandbox_terminal(&phases, &write).await?;
            let fail_cold_workspace = match create_failed_write(result, ctx.lease.op_kind) {
                CreateFailedWrite::ConfirmReplay => {
                    return replay::confirm_replay(&persisted, &ctx.lease, claim_cleanup.as_ref())
                        .map_err(ApplyError::Domain);
                }
                CreateFailedWrite::Return(result) => return Ok(result),
                CreateFailedWrite::VerifyHome {
                    fail_cold_workspace,
                } => fail_cold_workspace,
            };
            #[cfg(test)]
            crate::sandbox::worker::native_create::SettledCreateRollbackDigest::record(
                &parent.id, &canonical, &persisted,
            );
            replay::verify_rollback_home(&persisted, parent, &failed, ctx, detached_home.as_ref())
                .map_err(ApplyError::Domain)?;
            let workspace_failure = if fail_cold_workspace {
                Box::pin(self.fail_cold_workspace(&mut scope, &persisted, &failed, at)).await?
            } else {
                None
            };
            let session = scope.release();
            match create_failed_child(startup.as_ref(), workspace_failure) {
                CreateFailedChild::Startup(startup) => {
                    Box::pin(fail_create_startup(
                        self,
                        session,
                        parent,
                        ctx,
                        startup,
                        &failure,
                        &command_failure,
                    ))
                    .await?;
                }
                CreateFailedChild::WorkspaceEvent(event) => {
                    crate::store::sandbox_events::append_in_transaction(
                        self,
                        session,
                        &parent.id,
                        at.to_owned(),
                        event,
                    )
                    .await?;
                }
                CreateFailedChild::None => {}
            }
            record_create_rollback_debts(
                self,
                session,
                &failed,
                ctx,
                mongodb::bson::DateTime::now().timestamp_millis(),
            )
            .await?;
            let event = crate::store::sandbox_events::append_in_transaction(
                self,
                session,
                &parent.id,
                at.to_owned(),
                layer2_core::sandbox::SandboxEventKind::Failed { failure },
            )
            .await?;
            crate::store::sandbox_usage::lifecycle_event(
                self,
                session,
                &event,
                Some(parent.revision),
            )
            .await?;
            Ok(result)
        }
        .await;
        match create_rollback_completion::<_, mongodb::error::Error>(
            CreateRollbackObservation::Staged(result),
        ) {
            CreateRollbackAction::Commit => {}
            CreateRollbackAction::Abort(staged) => {
                session.abort_guarded().await.map_err(unavailable)?;
                let settled = commit_error(staged)?;
                return self.finish_create_rollback(
                    parent,
                    create_rollback_completion(CreateRollbackObservation::Aborted(settled)),
                );
            }
            _ => unreachable!("a staged rollback either commits or aborts"),
        }
        let observed = match commit_transaction(&mut session).await {
            CommitOutcome::Committed => CreateRollbackObservation::Committed,
            CommitOutcome::Unknown(error) => CreateRollbackObservation::Unknown(error),
            CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                CreateRollbackObservation::Failed(error)
            }
        };
        let action = match create_rollback_completion(observed) {
            CreateRollbackAction::ReadTerminal(error) => {
                let confirmed = replay::confirm_unknown(
                    self,
                    &session,
                    &ctx.lease,
                    write.replay(),
                    claim_cleanup.as_ref(),
                    error,
                )
                .await?;
                create_rollback_completion(CreateRollbackObservation::Readback(confirmed))
            }
            action => action,
        };
        self.finish_create_rollback(parent, action)
    }

    fn finish_create_rollback(
        &self,
        parent: &Sandbox,
        action: CreateRollbackAction<ApplyError, mongodb::error::Error>,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        match action {
            CreateRollbackAction::Finish {
                result,
                wake_outbox,
            } => {
                if wake_outbox {
                    self.notify_outbox_committed(&parent.id);
                }
                Ok(result)
            }
            CreateRollbackAction::ReturnError(error) => Err(unavailable(error)),
            _ => unreachable!("a resolved Create rollback only returns its result"),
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

#[path = "terminal/children.rs"]
mod children;
use children::fail_agent;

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
        || &crate::store::agents::read_agent(&current).map_err(ApplyError::Domain)? != agent
    {
        return Err(conflict());
    }
    let child_lease = workspace_row
        .get_document("op_lease")
        .map_err(|error| corrupt(&error))?;
    if tree_row.get_document("op_lease").ok() != Some(child_lease) {
        return Err(conflict());
    }
    let child_authority: layer2_core::sandbox::lifecycle::ActiveOpLease =
        mongodb::bson::deserialize_from_document(child_lease.clone())
            .map_err(|error| corrupt(&error))?;
    if !matches_prepared_workspace(ctx, &child_authority) {
        return Err(conflict());
    }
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
    for (collection, row, fence, lease, status, fields) in [
        (
            &store.workspaces,
            &workspace_row,
            child_authority.op_fence,
            child_lease,
            "preparing",
            workspace_fields,
        ),
        (
            &store.worktrees,
            &tree_row,
            child_authority.op_fence,
            child_lease,
            "creating",
            worktree_fields,
        ),
    ] {
        let id = row.get_str("_id").map_err(|error| corrupt(&error))?;
        let revision = row.get_i64("revision").map_err(|error| corrupt(&error))?;
        let outcome = transition_with_fence_where(
            collection,
            session,
            id,
            fence,
            status,
            doc! {"revision": revision, "op_lease": lease},
            doc! {"$set": fields},
        )
        .await
        .map_err(|error| match error {
            GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
            GuardedWriteError::Invalid(_) => corrupt(&error),
        })?;
        if outcome != TransitionOutcome::Applied {
            return Err(conflict());
        }
    }
    fail_agent(store, session, parent, startup, failure, command_failure).await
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

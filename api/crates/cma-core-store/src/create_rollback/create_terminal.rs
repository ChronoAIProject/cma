//! End a rolled back Create with its children, debts and ledger in one transaction.
//!
//! The caller's store keeps the steps of other owners. They are passed as
//! functions and run in the same session at their original place.

use super::children::{fail_agent, RollbackChildWrites};
use super::create_terminal_rules::{
    child_end, child_is_ended, child_lease_is_shared, create_failure, end_is_committed,
    end_is_notified, fails_reserved_workspace, no_home_mark, parent_check, parent_is_unchanged,
    rolled_back_create_is_own, slot_release_is_own, startup_children_are_own, terminal_step,
    ChildEnd, ObservedParent, ParentCheck, RolledBackCreate, SlotRelease, StartupChildren,
    TerminalStep,
};
use super::rollback_home::{
    confirm_rollback_replay, confirm_unknown_rollback, verify_rollback_home,
};
use super::rollback_home_rules::settled_rollback;
use super::terminal_receipt::{
    bind_rollback_home, status, validate_cleanup, RollbackRecordDecoder,
};
use super::{CreateRollbackReceipt, CreateStartup, DetachedHomeAuthority};
use crate::agent_log_segments::transaction_scope::TransactionScope;
use crate::create_progress::{
    matches_prepared_workspace, settle_create_work, CREATE_PUBLICATION_AT,
};
use crate::guarded::{check_fence, transition_with_fence_where};
use crate::sandbox_transactions::operation_completion::SandboxTerminalWrite;
use crate::sandbox_transactions::operation_phase::{SandboxPhaseStore, SandboxPhases};
use crate::sandbox_transactions::operation_phase_rules::fence_refusal;
use crate::sandbox_transactions::phase_write::{store_error, unavailable};
use crate::sandbox_transactions::{conflict, corrupt, ApplyError};
use crate::transaction_terminal::publication::{commit_transaction, CommitOutcome};
use crate::transaction_terminal::GuardedTerminal as _;
use crate::work_schema::sandbox_terminal_receipt_fence;
use crate::workspaces::{read_workspace, workspace_replacement_fields};
use crate::worktrees::rules::cas_matched_one;
use crate::worktrees::{read_worktree, worktree_replacement_fields};
use crate::CoreStore;
use cma_operation_runner::fenced_timeout::{
    Confirmed, OperationContext, QuiescenceProof, RollbackCause,
};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::agent_io::{CommandFailure, CommandFailureCode};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::{
    Agent, Sandbox, SandboxEvent, SandboxEventKind, SandboxStatus, SandboxStoreError, TypedFailure,
    WorkspaceStatus, WorktreeStatus,
};
use layer2_core::SandboxId;
use layer3_adapter::agent_sandbox::NativePoolCleanup;
use mongodb::bson::{deserialize_from_document, doc, serialize_to_document, Document};
use mongodb::{ClientSession, Collection};
use serde::Serialize;

/// The stored release origin. Callers keep this path until they use Domain directly.
pub use cma_sandbox_domain::outbox_debt::OwnerSlotReleaseOrigin;

type Ending<'a, T> = BoxFuture<'a, Result<T, ApplyError>>;

/// What the caller's store does for the end of a Create.
pub struct CreateEndCalls<S> {
    pub decode: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    pub encode: fn(&Sandbox) -> Result<Document, SandboxStoreError>,
    pub decode_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
    /// The decoders of an ended Create row.
    pub ended_row: RollbackRecordDecoder,
    /// The Agent field that holds its settled operation.
    pub settled_operation_field: &'static str,
    /// Fail the Workspace that a cold Create reserved.
    pub fail_workspace: for<'b, 's> fn(
        &'b S,
        &'b mut TransactionScope<'s>,
        &'b Document,
        &'b EndedCreate<'b>,
    ) -> Ending<'b, Option<SandboxEventKind>>,
    /// Leave the debts of the credential and the Home.
    pub record_debts: for<'b> fn(
        &'b S,
        &'b mut ClientSession,
        &'b Sandbox,
        &'b OperationContext,
    ) -> Ending<'b, ()>,
    pub append_event: for<'b> fn(
        &'b S,
        &'b mut ClientSession,
        &'b SandboxId,
        String,
        SandboxEventKind,
    ) -> Ending<'b, SandboxEvent>,
    /// Meter the failed successor of this revision.
    pub record_usage:
        for<'b> fn(&'b S, &'b mut ClientSession, &'b SandboxEvent, u64) -> Ending<'b, ()>,
    /// Wake the outbox after the end is stored.
    pub notify: fn(&S, &SandboxId),
}

/// One Create that has failed, with the values that its row and children store.
pub struct EndedCreate<'a> {
    pub ctx: &'a OperationContext,
    pub parent: &'a Sandbox,
    pub startup: Option<&'a CreateStartup>,
    pub failed: Sandbox,
    pub failure: TypedFailure,
    pub command_failure: CommandFailure,
}

#[derive(Serialize)]
struct StartupFailureReceipt<'a> {
    startup: &'a CreateStartup,
    failure: &'a CommandFailure,
}

impl<'a> EndedCreate<'a> {
    /// Fail the parent whose Home is already bound.
    // formal: blocked — Drop the runtime, settle the work and fail the parent. | Layer 2 Sandbox aggregate | Decided by create_rollback::create_terminal_rules::create_failure. | create_terminal::a_create_ends_failed_and_settled
    pub fn of(
        ctx: &'a OperationContext,
        parent: &'a Sandbox,
        startup: Option<&'a CreateStartup>,
        mut failed: Sandbox,
        cause: RollbackCause,
        at: &str,
    ) -> Result<Self, SandboxStoreError> {
        failed.runtime = None;
        settle_create_work(&mut failed, at);
        let (class, detail) = create_failure(cause);
        let failure = TypedFailure {
            class: class.into(),
            detail: detail.into(),
        };
        failed
            .transition(SandboxStatus::Failed, at.to_owned(), Some(failure.clone()))
            .map_err(invalid)?;
        failed.validate().map_err(invalid)?;
        Ok(Self {
            ctx,
            parent,
            startup,
            failed,
            failure,
            command_failure: CommandFailure {
                at: at.into(),
                code: CommandFailureCode::RuntimeUnavailable,
            },
        })
    }

    /// The fields of the failed row, with the slot release and the time of the end.
    // formal: blocked — Encode the failed parent and add the release, the time and the mark. | BSON and Layer 2 Sandbox aggregate | Decided by create_rollback::create_terminal_rules::no_home_mark. | create_terminal::an_ended_create_releases_its_slot_once
    pub fn fields(
        &self,
        encode: fn(&Sandbox) -> Result<Document, SandboxStoreError>,
    ) -> Result<Document, SandboxStoreError> {
        let mut fields = encode(&self.failed)?;
        fields.extend(create_slot_release(self.ctx)?);
        fields.insert(CREATE_PUBLICATION_AT, self.at());
        if let Some(mark) = no_home_mark(self.failed.lifecycle.home.as_ref()) {
            fields.insert("op_create_no_home", mark);
        }
        Ok(fields)
    }

    /// The startup and its failure, as the receipt digest covers them.
    // formal: blocked — Encode the startup with its failure. Without a startup the document is empty. | BSON | No choice here. | create_terminal::a_startup_is_part_of_the_receipt
    pub fn companions(&self) -> Result<Document, SandboxStoreError> {
        self.startup
            .map(|startup| {
                serialize_to_document(&StartupFailureReceipt {
                    startup,
                    failure: &self.command_failure,
                })
                .map_err(invalid)
            })
            .transpose()
            .map(Option::unwrap_or_default)
    }

    // formal: no decision — Borrow the time of the end.
    pub fn at(&self) -> &str {
        &self.command_failure.at
    }
}

/// Add these fields to the guarded Failed publication in the transaction
/// holding the owner admission fence.
// formal: blocked — Borrow the operation and write its release origin. | BSON | Decided by create_rollback::create_terminal_rules::slot_release_is_own. | create_terminal::only_a_create_rollback_releases_the_slot
pub fn create_slot_release(ctx: &OperationContext) -> Result<Document, SandboxStoreError> {
    if !slot_release_is_own(SlotRelease {
        resource: &ctx.resource,
        phase: ctx.lease.phase,
        kind: ctx.lease.op_kind,
        operation_id: &ctx.lease.op_id,
        origin_fence: ctx.lease.originating_fence(),
        fence: ctx.lease.op_fence,
    }) {
        return Err(SandboxStoreError::Conflict);
    }
    let origin = OwnerSlotReleaseOrigin {
        op_id: Some(ctx.lease.op_id.clone()),
        op_fence: ctx.lease.originating_fence(),
    };
    Ok(doc! {
        "owner_slot_released": true,
        "owner_slot_release_origin": serialize_to_document(&origin).map_err(invalid)?,
    })
}

impl CoreStore {
    /// Commit rollback only after a qualified provider absence proof.
    // formal: blocked — Prepare the end, look for a settled one, then stage and finish it in one transaction. | MongoDB driver and Layer 2 Sandbox aggregate | Decided by create_rollback::create_terminal_rules::rolled_back_create_is_own and create_rollback::create_terminal_rules::end_is_committed. | create_terminal::a_foreign_or_ended_create_is_refused_before_any_read
    pub async fn end_create_rollback<S: SandboxPhaseStore + RollbackChildWrites>(
        &self,
        store: &S,
        ctx: &OperationContext,
        (proof, cause): (QuiescenceProof, RollbackCause),
        receipt: CreateRollbackReceipt,
        at: &str,
        calls: CreateEndCalls<S>,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let CreateRollbackReceipt {
            parent,
            startup,
            observed_home,
            detached_home,
            claim_cleanup,
        } = receipt;
        if !rolled_back_create_is_own(RolledBackCreate {
            kind: ctx.lease.op_kind,
            sandbox_id: ctx.sandbox_id.as_str(),
            parent_id: parent.id.as_str(),
            parent_status: parent.status,
            has_startup: startup.is_some(),
        }) {
            return Err(SandboxStoreError::Conflict);
        }
        let at = self.create_publication_at(ctx, at).await?;
        let (detached, cleanup) = (detached_home.as_ref(), claim_cleanup.as_ref());
        let mut failed = parent.clone();
        bind_rollback_home(
            &mut failed,
            ctx.lease.op_kind,
            observed_home,
            detached,
            cleanup,
        )?;
        let end = EndedCreate::of(ctx, &parent, startup.as_ref(), failed, cause, &at)?;
        let fields = end.fields(calls.encode)?;
        let companions = end.companions()?;
        let phases = SandboxPhases {
            store,
            status: "provisioning",
        };
        let write = phases.prepare_create_rollback(ctx, proof, cause, fields, companions)?;
        let client = self.database().client();
        let mut session = client.start_session().await.map_err(unavailable)?;
        let state = self
            .read_settled_create_rollback(
                &mut session,
                &ctx.sandbox_id,
                &ctx.lease,
                write.replay(),
                cleanup,
                calls.ended_row,
            )
            .await?;
        if let Some(settled) = settled_rollback(state) {
            return Ok(notified(store, &parent.id, settled, calls.notify));
        }
        let scope = TransactionScope::start(&mut session)
            .await
            .map_err(unavailable)?;
        let staged = self
            .stage_create_end(&phases, scope, &write, &end, (detached, cleanup), &calls)
            .await;
        if !end_is_committed(staged.as_ref().ok().copied()) {
            session.abort_guarded().await.map_err(unavailable)?;
            let ended = staged.map_err(store_error)?;
            return Ok(notified(store, &parent.id, ended, calls.notify));
        }
        let ended = finish_create_end(store, &mut session, ctx, &write, cleanup, calls.ended_row);
        Ok(notified(store, &parent.id, ended.await?, calls.notify))
    }

    /// Write the failed row under its fence, then its children, debts and ledger.
    // formal: blocked — Check the fence and the parent, write the row, then every step that follows it in the same transaction. | MongoDB driver and Layer 2 Sandbox aggregate | Decided by sandbox_transactions::operation_phase_rules::fence_refusal, create_rollback::create_terminal_rules::terminal_step, create_rollback::create_terminal_rules::fails_reserved_workspace and create_rollback::create_terminal_rules::child_end. | create_terminal::an_unanswered_read_ends_nothing
    async fn stage_create_end<S: SandboxPhaseStore + RollbackChildWrites>(
        &self,
        phases: &SandboxPhases<'_, S>,
        mut scope: TransactionScope<'_>,
        write: &SandboxTerminalWrite,
        end: &EndedCreate<'_>,
        (detached, cleanup): (Option<&DetachedHomeAuthority>, Option<&NativePoolCleanup>),
        calls: &CreateEndCalls<S>,
    ) -> Result<Confirmed<()>, ApplyError> {
        let (store, ctx, parent) = (phases.store, end.ctx, end.parent);
        let sandboxes = self.sandboxes();
        let fence = ctx.lease.op_fence;
        let fence = check_fence(&sandboxes, scope.session(), parent.id.as_str(), fence).await?;
        if let Some(refused) = fence_refusal(fence) {
            return Ok(refused);
        }
        let stored = self
            .guard_rollback_parent(&mut scope, parent, calls.decode, calls.ended_row)
            .await?;
        validate_cleanup(&stored, ctx.lease.op_kind, cleanup).map_err(ApplyError::Domain)?;
        let written = phases
            .publish_terminal_in_session(write, scope.session())
            .await?;
        match terminal_step(written) {
            TerminalStep::ConfirmReplay => {
                return confirm_rollback_replay(&stored, &ctx.lease, cleanup, calls.ended_row)
                    .map_err(ApplyError::Domain);
            }
            TerminalStep::Return => return Ok(written),
            TerminalStep::EndChildren => {}
        }
        verify_rollback_home(&stored, parent, &end.failed, ctx, detached)
            .map_err(ApplyError::Domain)?;
        let workspace = if fails_reserved_workspace(ctx.lease.op_kind) {
            (calls.fail_workspace)(store, &mut scope, &stored, end).await?
        } else {
            None
        };
        let session = scope.release();
        let at = || end.at().to_owned();
        match child_end(end.startup, workspace) {
            ChildEnd::Startup(startup) => {
                self.fail_startup_children(store, session, end, startup, calls)
                    .await?;
            }
            ChildEnd::Workspace(event) => {
                (calls.append_event)(store, session, &parent.id, at(), event).await?;
            }
            ChildEnd::None => {}
        }
        (calls.record_debts)(store, session, &end.failed, ctx).await?;
        let failure = end.failure.clone();
        let event = SandboxEventKind::Failed { failure };
        let event = (calls.append_event)(store, session, &parent.id, at(), event).await?;
        (calls.record_usage)(store, session, &event, parent.revision).await?;
        Ok(written)
    }

    /// Lock the same owner admission row before publishing a create slot release.
    // formal: blocked — Read the parent, then compare it and advance the fence of its owner, or read its receipt. | MongoDB driver and Layer 2 Sandbox aggregate | Decided by create_rollback::create_terminal_rules::parent_check, create_rollback::create_terminal_rules::parent_is_unchanged and worktrees::rules::cas_matched_one. | create_terminal::a_changed_parent_is_refused
    async fn guard_rollback_parent(
        &self,
        scope: &mut TransactionScope<'_>,
        parent: &Sandbox,
        decode: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
        ended_row: RollbackRecordDecoder,
    ) -> Result<Document, ApplyError> {
        let row = scope
            .find_one(&self.sandboxes(), doc! {"_id": parent.id.as_str()})
            .await
            .map_err(ApplyError::Driver)?
            .ok_or_else(conflict)?;
        match parent_check(status(&row).map_err(ApplyError::Domain)?) {
            ParentCheck::CompareAndLock => {
                let current = decode(&row).map_err(ApplyError::Domain)?;
                if !observes_same_parent(&current, parent) {
                    return Err(conflict());
                }
                let owner = scope
                    .update_one(
                        &self.sandbox_admissions(),
                        doc! {"_id": parent.owner.as_str()},
                        doc! {"$inc": {"fence": 1_i64}},
                    )
                    .await
                    .map_err(ApplyError::Driver)?;
                if !cas_matched_one(owner.matched_count) {
                    return Err(conflict());
                }
            }
            ParentCheck::ReadReceipt => {
                (ended_row.read_lease)(&row).map_err(ApplyError::Domain)?;
                sandbox_terminal_receipt_fence(&row).map_err(ApplyError::Domain)?;
            }
        }
        Ok(row)
    }

    /// Fail Workspace, Worktree and Agent of a prepared Create.
    // formal: blocked — Read the three children, check their owners and lease, then write each under its own fence. | MongoDB driver, BSON and Layer 2 Sandbox aggregate | Decided by create_rollback::create_terminal_rules::startup_children_are_own, create_rollback::create_terminal_rules::child_lease_is_shared and create_rollback::create_terminal_rules::child_is_ended. | create_terminal::an_unanswered_child_read_fails_no_child
    pub async fn fail_startup_children<S: RollbackChildWrites>(
        &self,
        store: &S,
        session: &mut ClientSession,
        end: &EndedCreate<'_>,
        startup: &CreateStartup,
        calls: &CreateEndCalls<S>,
    ) -> Result<(), ApplyError> {
        let agent = &startup.agent;
        let (workspaces, worktrees) = (self.workspaces(), self.worktree_rows());
        let workspace_row = startup_row(&workspaces, agent.workspace_id.as_str(), session).await?;
        let tree_row = startup_row(&worktrees, agent.worktree_id.as_str(), session).await?;
        let mut workspace = read_workspace(&workspace_row).map_err(ApplyError::Domain)?;
        let mut worktree = read_worktree(&tree_row).map_err(ApplyError::Domain)?;
        let agent_row = startup_row(&self.agents(), agent.id.as_str(), session).await?;
        let children = StartupChildren {
            sandbox_id: end.parent.id.as_str(),
            owner: end.parent.owner.as_str(),
            agent_id: agent.id.as_str(),
            workspace_id: workspace.id.as_str(),
            workspace_sandbox: workspace.sandbox_id.as_str(),
            workspace_owner: workspace.owner.as_str(),
            worktree_sandbox: worktree.sandbox_id.as_str(),
            worktree_workspace: worktree.workspace_id.as_str(),
            worktree_owner: worktree.owner.as_str(),
            worktree_agent: worktree.agent_id.as_ref().map(|id| id.as_str()),
        };
        let own = startup_children_are_own(
            children,
            || (calls.decode_agent)(&agent_row),
            |stored| stored == agent,
        );
        if !own.map_err(ApplyError::Domain)? {
            return Err(conflict());
        }
        let lease = shared_child_lease(end.ctx, &workspace_row, &tree_row)?;
        workspace
            .transition(
                WorkspaceStatus::Failed,
                end.at().to_owned(),
                Some(end.failure.clone()),
            )
            .map_err(corrupt)?;
        worktree
            .transition(WorktreeStatus::Failed)
            .map_err(corrupt)?;
        let workspace = workspace_replacement_fields(&workspace).map_err(ApplyError::Domain)?;
        let worktree = worktree_replacement_fields(&worktree).map_err(ApplyError::Domain)?;
        for (collection, row, status, fields) in [
            (&workspaces, &workspace_row, "preparing", workspace),
            (&worktrees, &tree_row, "creating", worktree),
        ] {
            end_child(collection, session, row, status, &lease, fields).await?;
        }
        fail_agent(
            store,
            session,
            end.parent,
            startup,
            &end.failure,
            &end.command_failure,
            calls.settled_operation_field,
        )
        .await
    }
}

/// Commit the staged end. An uncertain commit is confirmed from its row.
// formal: blocked — Commit, and read the row back when the answer is lost. | MongoDB driver | No choice here. The driver names the outcome and the readback confirms the exact row. | rollback_home::an_uncertain_rollback_is_confirmed_from_its_row
async fn finish_create_end<S: SandboxPhaseStore>(
    store: &S,
    session: &mut ClientSession,
    ctx: &OperationContext,
    write: &SandboxTerminalWrite,
    cleanup: Option<&NativePoolCleanup>,
    ended_row: RollbackRecordDecoder,
) -> Result<Confirmed<()>, SandboxStoreError> {
    match commit_transaction(session).await {
        CommitOutcome::Committed => Ok(Confirmed::Applied(())),
        CommitOutcome::Unknown(error) => {
            let replay = write.replay();
            confirm_unknown_rollback(
                store, session, &ctx.lease, replay, cleanup, error, ended_row,
            )
            .await
        }
        CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => Err(unavailable(error)),
    }
}

/// Wake the outbox when the end is stored, then return it.
// formal: core — Notify only an end that is stored. | create_rollback::create_terminal_rules::end_is_notified
fn notified<S>(
    store: &S,
    sandbox: &SandboxId,
    ended: Confirmed<()>,
    notify: fn(&S, &SandboxId),
) -> Confirmed<()> {
    if end_is_notified(ended) {
        notify(store, sandbox);
    }
    ended
}

// formal: blocked — Borrow the five compared values of both Sandboxes. | Layer 2 Sandbox aggregate | Decided by create_rollback::create_terminal_rules::parent_is_unchanged. | create_terminal::a_changed_parent_is_refused
pub fn observes_same_parent(stored: &Sandbox, observed: &Sandbox) -> bool {
    parent_is_unchanged(
        &ObservedParent {
            owner: stored.owner.as_str(),
            origin: &stored.origin,
            revision: stored.revision,
            runtime: &stored.runtime,
            home: &stored.lifecycle.home,
        },
        &ObservedParent {
            owner: observed.owner.as_str(),
            origin: &observed.origin,
            revision: observed.revision,
            runtime: &observed.runtime,
            home: &observed.lifecycle.home,
        },
        |stored, observed| stored == observed,
        |stored, observed| stored == observed,
        |stored, observed| stored == observed,
    )
}

/// The lease that Workspace and Worktree of this startup hold together.
#[derive(Debug)]
pub struct ChildLease {
    pub stored: Document,
    pub fence: u64,
}

// formal: blocked — Read both stored leases, compare them and decode the shared one. | BSON | Decided by create_rollback::create_terminal_rules::child_lease_is_shared and create_progress::rules::prepared_workspace_is_own. | create_terminal::both_children_hold_one_lease
pub fn shared_child_lease(
    ctx: &OperationContext,
    workspace_row: &Document,
    tree_row: &Document,
) -> Result<ChildLease, ApplyError> {
    let stored = workspace_row.get_document("op_lease").map_err(corrupt)?;
    let worktree = tree_row.get_document("op_lease").ok();
    if !child_lease_is_shared(stored, worktree, |worktree, workspace| {
        worktree == workspace
    }) {
        return Err(conflict());
    }
    let lease: ActiveOpLease = deserialize_from_document(stored.clone()).map_err(corrupt)?;
    if !matches_prepared_workspace(ctx, &lease) {
        return Err(conflict());
    }
    Ok(ChildLease {
        stored: stored.clone(),
        fence: lease.op_fence,
    })
}

// formal: blocked — Write one failed child under its fence, revision and lease. | MongoDB driver and BSON | Decided by create_rollback::create_terminal_rules::child_is_ended. | create_terminal::an_unanswered_child_read_fails_no_child
async fn end_child(
    collection: &Collection<Document>,
    session: &mut ClientSession,
    row: &Document,
    status: &'static str,
    lease: &ChildLease,
    fields: Document,
) -> Result<(), ApplyError> {
    let id = row.get_str("_id").map_err(corrupt)?;
    let revision = row.get_i64("revision").map_err(corrupt)?;
    let outcome = transition_with_fence_where(
        collection,
        session,
        id,
        lease.fence,
        status,
        doc! {"revision": revision, "op_lease": &lease.stored},
        doc! {"$set": fields},
    )
    .await
    .map_err(ApplyError::from)?;
    if child_is_ended(outcome) {
        Ok(())
    } else {
        Err(conflict())
    }
}

// formal: blocked — Read one child. A missing one is a conflict. | MongoDB driver | No choice here. The driver answers and a missing row is a conflict. | create_terminal::an_unanswered_child_read_fails_no_child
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
        .ok_or_else(conflict)
}

// formal: no decision — Name the text of a refused value.
fn invalid(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Corrupt(error.to_string())
}

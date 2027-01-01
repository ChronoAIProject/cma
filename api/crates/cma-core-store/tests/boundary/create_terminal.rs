use super::cold_receiver::context;
use super::create_progress::workspace_lease;
use super::create_rollback::cold_startup;
use super::operation_phase::Unanswered;
use super::retained_provider_readback::retained_source;
use super::retained_revive_readback::unreachable_session;
use super::sandbox_operation_completion::fenced;
use cma_core_store::create_rollback::children::RollbackChildWrites;
use cma_core_store::create_rollback::create_terminal::{
    create_slot_release, observes_same_parent, shared_child_lease, CreateEndCalls, EndedCreate,
};
use cma_core_store::create_rollback::create_terminal_rules::{
    child_end, child_is_ended, child_lease_is_shared, create_failure, end_is_committed,
    end_is_notified, fails_reserved_workspace, no_home_mark, parent_check,
    rolled_back_create_is_own, startup_children_are_own, terminal_step, ChildEnd, ParentCheck,
    RolledBackCreate, StartupChildren, TerminalStep,
};
use cma_core_store::create_rollback::terminal_receipt::RollbackRecordDecoder;
use cma_core_store::create_rollback::{CreateRollbackReceipt, CreateStartup};
use cma_core_store::guarded::TransitionOutcome;
use cma_core_store::sandbox_transactions::ApplyError;
use cma_operation_runner::fenced_timeout::{
    Confirmed, OperationContext, OperationResource, RollbackCause,
};
use layer2_core::sandbox::agent_io::{AdmissionReceipt, CommandFailure, CommandFailureCode};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{
    Agent, AgentLogEntry, Sandbox, SandboxEventKind, SandboxOrigin, SandboxStatus,
    SandboxStoreError, TypedFailure,
};
use layer2_core::SandboxId;
use mongodb::bson::{doc, serialize_to_document, Document};
use mongodb::ClientSession;
use std::cell::Cell;
use std::sync::LazyLock;

const AT: &str = "2026-12-31T00:00:00Z";

fn conflicts<T>(result: Result<T, SandboxStoreError>) -> bool {
    matches!(result, Err(SandboxStoreError::Conflict))
}

fn refused<T>(result: Result<T, ApplyError>) -> bool {
    matches!(result, Err(ApplyError::Domain(SandboxStoreError::Conflict)))
}

/// The parent of a Create that is still provisioning.
fn parent() -> Sandbox {
    // Each reserved Home is a new one, so every row of a test shares this source.
    static SOURCE: LazyLock<Sandbox> = LazyLock::new(retained_source);
    let mut parent = SOURCE.clone();
    parent.lifecycle = Default::default();
    parent.status = SandboxStatus::Provisioning;
    parent.runtime = None;
    parent.failure = None;
    parent.credential.current = None;
    parent.credential.delivered = false;
    parent.retired_at = None;
    parent
}

fn rollback(parent: &Sandbox) -> OperationContext {
    let mut ctx = context(OpExecPhase::FencingRollback);
    ctx.sandbox_id = parent.id.clone();
    ctx
}

fn receipt(parent: Sandbox, startup: Option<CreateStartup>) -> CreateRollbackReceipt {
    CreateRollbackReceipt {
        parent,
        startup,
        observed_home: None,
        detached_home: None,
        claim_cleanup: None,
    }
}

/// A store whose steps must not run.
fn unused_calls() -> CreateEndCalls<Unanswered> {
    CreateEndCalls {
        decode: |_| panic!("no row was read"),
        encode: |_| panic!("no row is written"),
        decode_agent: |_| panic!("no Agent was read"),
        ended_row: RollbackRecordDecoder {
            require_schema: |_| panic!("no ended row was read"),
            read_lease: |_| panic!("no lease was read"),
        },
        settled_operation_field: "settled",
        fail_workspace: |_, _, _, _| panic!("no Workspace fails"),
        record_debts: |_, _, _, _| panic!("no debt is left"),
        append_event: |_, _, _, _, _| panic!("no event is written"),
        record_usage: |_, _, _, _| panic!("no usage is written"),
        notify: |_, _| panic!("no end is stored"),
    }
}

#[async_trait::async_trait]
impl RollbackChildWrites for Unanswered {
    fn replacement_fields(&self, _agent: &Agent) -> Result<Document, SandboxStoreError> {
        panic!("no Agent fails")
    }

    fn startup_filter(
        &self,
        _agent_id: &str,
        _fence: u64,
        _revision: i64,
        _lease: Document,
    ) -> Result<Document, ApplyError> {
        panic!("no Agent fails")
    }

    async fn write_failed_startup(
        &self,
        _session: &mut ClientSession,
        _current: &Agent,
        _next: &Agent,
        _log: &AgentLogEntry,
        _fields: Document,
        _filter: Document,
    ) -> Result<(), ApplyError> {
        panic!("no Agent fails")
    }

    async fn append_event(
        &self,
        _session: &mut ClientSession,
        _sandbox_id: &SandboxId,
        _at: String,
        _kind: SandboxEventKind,
    ) -> Result<(), ApplyError> {
        panic!("no Agent fails")
    }

    async fn settle_failed_command(
        &self,
        _session: &mut ClientSession,
        _fence: u64,
        _receipt: &AdmissionReceipt,
        _hold: Option<&str>,
        _failure: &CommandFailure,
    ) -> Result<(), ApplyError> {
        panic!("no command fails")
    }
}

async fn end(
    ctx: &OperationContext,
    receipt: CreateRollbackReceipt,
) -> Result<Confirmed<()>, SandboxStoreError> {
    let store = Unanswered::new(None).await;
    let core =
        cma_core_store::sandbox_transactions::operation_phase::SandboxPhaseStore::core(&store);
    let proof = (fenced(ctx), RollbackCause::Deadline);
    core.end_create_rollback(&store, ctx, proof, receipt, AT, unused_calls())
        .await
}

#[tokio::test]
async fn a_foreign_or_ended_create_is_refused_before_any_read() {
    let parent = parent();
    let ctx = rollback(&parent);
    let mut foreign = ctx.clone();
    foreign.sandbox_id = SandboxId("sbx_other".into());
    assert!(conflicts(
        end(&foreign, receipt(parent.clone(), None)).await
    ));
    let mut ended = parent.clone();
    ended.status = SandboxStatus::Failed;
    assert!(conflicts(end(&ctx, receipt(ended, None)).await));
    let startup = Some(cold_startup().1);
    assert!(conflicts(end(&ctx, receipt(parent.clone(), startup)).await));
    let mut prepared = ctx;
    prepared.lease.op_kind = MajorOpKind::ClaimPreparedSandbox;
    assert!(conflicts(end(&prepared, receipt(parent, None)).await));
}

#[tokio::test]
async fn an_unanswered_read_ends_nothing() {
    let parent = parent();
    let ctx = rollback(&parent);
    assert!(matches!(
        end(&ctx, receipt(parent, None)).await,
        Err(SandboxStoreError::Unavailable(_))
    ));
}

#[test]
fn a_rollback_ends_its_own_create() {
    let cold = RolledBackCreate {
        kind: MajorOpKind::ProvisionSandbox,
        sandbox_id: "sbx_a",
        parent_id: "sbx_a",
        parent_status: SandboxStatus::Provisioning,
        has_startup: false,
    };
    let prepared = RolledBackCreate {
        kind: MajorOpKind::ClaimPreparedSandbox,
        has_startup: true,
        ..cold
    };
    assert!(rolled_back_create_is_own(cold) && rolled_back_create_is_own(prepared));
    for foreign in [
        RolledBackCreate {
            parent_id: "sbx_b",
            ..cold
        },
        RolledBackCreate {
            parent_status: SandboxStatus::Failed,
            ..cold
        },
        RolledBackCreate {
            has_startup: true,
            ..cold
        },
        RolledBackCreate {
            has_startup: false,
            ..prepared
        },
    ] {
        assert!(!rolled_back_create_is_own(foreign));
    }
}

#[test]
fn each_cause_has_its_own_failure() {
    let incomplete = "Sandbox creation did not complete";
    for (cause, class, detail) in [
        (
            RollbackCause::Deadline,
            "sandbox_create_timeout",
            incomplete,
        ),
        (
            RollbackCause::EffectRefused,
            "sandbox_create_refused",
            incomplete,
        ),
        (
            RollbackCause::CreateCredentialExpiry,
            "terminal_security",
            "The managed Sandbox credential expires within the safety margin",
        ),
    ] {
        assert_eq!(create_failure(cause), (class, detail));
    }
}

#[test]
fn a_create_ends_failed_and_settled() {
    let parent = parent();
    let ctx = rollback(&parent);
    let cause = RollbackCause::EffectRefused;
    let end = EndedCreate::of(&ctx, &parent, None, parent.clone(), cause, AT).unwrap();
    assert_eq!(end.failed.status, SandboxStatus::Failed);
    assert_eq!(end.failed.failure.as_ref(), Some(&end.failure));
    assert_eq!(end.failure.class, "sandbox_create_refused");
    assert_eq!(end.failed.revision, parent.revision + 1);
    assert!(end.failed.runtime.is_none() && end.failed.work.lease.is_none());
    assert_eq!((end.at(), end.failed.work.ready_at.as_str()), (AT, AT));
    let code = CommandFailureCode::RuntimeUnavailable;
    assert_eq!(
        end.command_failure,
        CommandFailure {
            code,
            at: AT.into()
        }
    );
    // An ended Create does not fail again.
    let ended = end.failed.clone();
    assert!(matches!(
        EndedCreate::of(&ctx, &parent, None, ended, cause, AT),
        Err(SandboxStoreError::Corrupt(_))
    ));
}

#[test]
fn an_ended_create_releases_its_slot_once() {
    let parent = parent();
    let mut ctx = rollback(&parent);
    let cause = RollbackCause::Deadline;
    let end = EndedCreate::of(&ctx, &parent, None, parent.clone(), cause, AT).unwrap();
    let encode = |sandbox: &Sandbox| Ok(doc! {"status": sandbox.status.as_str()});
    assert_eq!(
        end.fields(encode).unwrap(),
        doc! {
            "status": "failed",
            "owner_slot_released": true,
            "owner_slot_release_origin": {"op_id": "create", "op_fence": 6_i64},
            "op_create_publication_at": AT,
            "op_create_no_home": true,
        }
    );
    ctx.lease.phase = OpExecPhase::Executing;
    let end = EndedCreate::of(&ctx, &parent, None, parent.clone(), cause, AT).unwrap();
    assert!(conflicts(end.fields(encode)));
    let corrupt = |_: &Sandbox| Err(SandboxStoreError::Corrupt("record".into()));
    assert!(matches!(
        end.fields(corrupt),
        Err(SandboxStoreError::Corrupt(_))
    ));
}

#[test]
fn an_ended_create_without_a_home_says_so() {
    assert_eq!(no_home_mark::<u8>(None), Some(true));
    assert_eq!(no_home_mark(Some(&1)), None);
}

#[test]
fn a_startup_is_part_of_the_receipt() {
    let parent = parent();
    let ctx = rollback(&parent);
    let cause = RollbackCause::Deadline;
    let end = |startup| {
        EndedCreate::of(&ctx, &parent, startup, parent.clone(), cause, AT)
            .unwrap()
            .companions()
            .unwrap()
    };
    assert_eq!(end(None), doc! {});
    let startup = cold_startup().1;
    let code = CommandFailureCode::RuntimeUnavailable;
    let failure = CommandFailure {
        code,
        at: AT.into(),
    };
    assert_eq!(
        end(Some(&startup)),
        doc! {
            "startup": serialize_to_document(&startup).unwrap(),
            "failure": serialize_to_document(&failure).unwrap(),
        }
    );
}

#[test]
fn only_a_create_rollback_releases_the_slot() {
    let ctx = rollback(&parent());
    let origin = |op_fence: i64| {
        doc! {
            "owner_slot_released": true,
            "owner_slot_release_origin": {"op_id": "create", "op_fence": op_fence},
        }
    };
    assert_eq!(create_slot_release(&ctx), Ok(origin(6)));
    let changed = |change: fn(&mut OperationContext)| {
        let mut ctx = ctx.clone();
        change(&mut ctx);
        create_slot_release(&ctx)
    };
    let prepared = |ctx: &mut OperationContext| {
        ctx.lease.op_kind = MajorOpKind::ClaimPreparedSandbox;
    };
    assert_eq!(changed(prepared), Ok(origin(6)));
    // The original fence may be the current one, never a later one.
    assert_eq!(changed(|ctx| ctx.lease.op_fence = 6), Ok(origin(6)));
    assert!(conflicts(changed(|ctx| ctx.lease.op_fence = 5)));
    assert!(conflicts(changed(|ctx| {
        ctx.lease.phase = OpExecPhase::Executing;
    })));
    assert!(conflicts(changed(|ctx| {
        ctx.lease.op_kind = MajorOpKind::PauseSandbox;
    })));
    assert!(conflicts(changed(|ctx| {
        ctx.resource = OperationResource::Agent("agt_a".into());
    })));
    assert!(conflicts(changed(|ctx| ctx.lease.op_id.clear())));
}

#[test]
fn only_a_provisioning_parent_is_locked() {
    assert_eq!(
        parent_check(SandboxStatus::Provisioning),
        ParentCheck::CompareAndLock
    );
    for ended in [SandboxStatus::Failed, SandboxStatus::Active] {
        assert_eq!(parent_check(ended), ParentCheck::ReadReceipt);
    }
}

#[test]
fn a_changed_parent_is_refused() {
    let observed = parent();
    assert!(observes_same_parent(&observed, &observed));
    let changed = |change: fn(&mut Sandbox)| {
        let mut stored = observed.clone();
        change(&mut stored);
        observes_same_parent(&stored, &observed)
    };
    assert!(changed(|stored| stored.name.push('x')));
    assert!(!changed(|stored| stored.owner.0.push('x')));
    assert!(!changed(|stored| {
        stored.origin = SandboxOrigin::Lifecycle {
            operation_id: "other".into(),
        };
    }));
    assert!(!changed(|stored| stored.revision += 1));
    assert!(!changed(|stored| {
        stored.runtime = Some(layer2_core::sandbox::RuntimeBinding {
            boot_id: None,
            runtime_id: "runtime".into(),
            runtime_version: "image".into(),
            provision_generation: Some(1),
            bound_at: AT.into(),
        });
    }));
    assert!(!changed(|stored| {
        let id = stored.id.clone();
        stored.lifecycle.home = Some(Box::new(super::cold_receiver::native_home(&id)));
    }));
}

#[test]
fn only_a_written_end_reaches_the_children() {
    for (written, step) in [
        (Confirmed::Applied(()), TerminalStep::EndChildren),
        (Confirmed::Replayed(()), TerminalStep::ConfirmReplay),
        (Confirmed::StaleFence, TerminalStep::Return),
        (Confirmed::Superseded, TerminalStep::Return),
    ] {
        assert_eq!(terminal_step(written), step);
    }
}

#[test]
fn only_a_written_end_is_committed() {
    assert!(end_is_committed(Some(Confirmed::Applied(()))));
    for staged in [
        Some(Confirmed::Replayed(())),
        Some(Confirmed::StaleFence),
        Some(Confirmed::Superseded),
        None,
    ] {
        assert!(!end_is_committed(staged));
    }
}

#[test]
fn only_a_stored_end_is_notified() {
    assert!(end_is_notified(Confirmed::Applied(())));
    assert!(end_is_notified(Confirmed::Replayed(())));
    assert!(!end_is_notified(Confirmed::StaleFence));
    assert!(!end_is_notified(Confirmed::Superseded));
}

#[test]
fn only_a_cold_create_fails_its_reserved_workspace() {
    assert!(fails_reserved_workspace(MajorOpKind::ProvisionSandbox));
    assert!(!fails_reserved_workspace(MajorOpKind::ClaimPreparedSandbox));
}

#[test]
fn a_startup_comes_before_a_reserved_workspace() {
    assert_eq!(child_end(Some(1), None::<u8>), ChildEnd::Startup(1));
    assert_eq!(child_end(Some(1), Some(2)), ChildEnd::Startup(1));
    assert_eq!(child_end(None::<u8>, Some(2)), ChildEnd::Workspace(2));
    assert_eq!(child_end(None::<u8>, None::<u8>), ChildEnd::None);
}

#[test]
fn a_startup_fails_only_its_own_children() {
    let children = StartupChildren {
        sandbox_id: "sbx_a",
        owner: "owner",
        agent_id: "agt_a",
        workspace_id: "wks_a",
        workspace_sandbox: "sbx_a",
        workspace_owner: "owner",
        worktree_sandbox: "sbx_a",
        worktree_workspace: "wks_a",
        worktree_owner: "owner",
        worktree_agent: Some("agt_a"),
    };
    let reads = Cell::new(0);
    let judge = |children, stored: Result<u8, &'static str>| {
        let read = || {
            reads.set(reads.get() + 1);
            stored
        };
        startup_children_are_own(children, read, |agent| *agent == 1)
    };
    assert_eq!(judge(children, Ok(1)), Ok(true));
    assert_eq!(judge(children, Ok(2)), Ok(false));
    assert_eq!(judge(children, Err("record")), Err("record"));
    assert_eq!(reads.get(), 3);
    for foreign in [
        StartupChildren {
            workspace_sandbox: "sbx_b",
            ..children
        },
        StartupChildren {
            workspace_owner: "other",
            ..children
        },
        StartupChildren {
            worktree_sandbox: "sbx_b",
            ..children
        },
        StartupChildren {
            worktree_workspace: "wks_b",
            ..children
        },
        StartupChildren {
            worktree_owner: "other",
            ..children
        },
        StartupChildren {
            worktree_agent: Some("agt_b"),
            ..children
        },
        StartupChildren {
            worktree_agent: None,
            ..children
        },
    ] {
        // Foreign children are a conflict also when the Agent cannot be read.
        assert_eq!(judge(foreign, Err("record")), Ok(false));
    }
    assert_eq!(reads.get(), 3);
}

#[test]
fn both_children_hold_one_lease() {
    assert!(child_lease_is_shared(&1, Some(&1), |tree, workspace| tree == workspace));
    assert!(!child_lease_is_shared(&1, Some(&2), |tree, workspace| tree == workspace));
    assert!(!child_lease_is_shared(&1, None, |_, _| panic!(
        "no Worktree lease"
    )));

    // The Create was admitted under fence 6, so its Workspace starts at 5.
    let ctx = rollback(&parent());
    let held = serialize_to_document(&workspace_lease(&ctx, 5)).unwrap();
    let row = |lease: &Document| doc! {"op_lease": lease};
    let shared = shared_child_lease(&ctx, &row(&held), &row(&held)).unwrap();
    assert_eq!((&shared.stored, shared.fence), (&held, 5));
    let later = serialize_to_document(&workspace_lease(&ctx, 6)).unwrap();
    assert!(refused(shared_child_lease(&ctx, &row(&held), &row(&later))));
    assert!(refused(shared_child_lease(&ctx, &row(&held), &doc! {})));
    assert!(refused(shared_child_lease(
        &ctx,
        &row(&later),
        &row(&later)
    )));
    // A Workspace without a lease is a damaged row, not a foreign one.
    assert!(matches!(
        shared_child_lease(&ctx, &doc! {}, &row(&held)),
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(_)))
    ));
}

#[test]
fn only_an_applied_write_ends_a_child() {
    assert!(child_is_ended(TransitionOutcome::Applied));
    assert!(!child_is_ended(TransitionOutcome::StaleFence));
    assert!(!child_is_ended(TransitionOutcome::Superseded));
}

#[tokio::test]
async fn an_unanswered_child_read_fails_no_child() {
    let parent = parent();
    let ctx = rollback(&parent);
    let startup = cold_startup().1;
    let end = EndedCreate {
        ctx: &ctx,
        parent: &parent,
        startup: Some(&startup),
        failed: parent.clone(),
        failure: TypedFailure {
            class: "sandbox_create_refused".into(),
            detail: "Sandbox creation did not complete".into(),
        },
        command_failure: CommandFailure {
            code: CommandFailureCode::RuntimeUnavailable,
            at: AT.into(),
        },
    };
    let store = Unanswered::new(None).await;
    let (_database, core, mut session) = unreachable_session().await;
    let failed = core
        .fail_startup_children(&store, &mut session, &end, &startup, &unused_calls())
        .await;
    assert!(matches!(failed, Err(ApplyError::Driver(_))));
}

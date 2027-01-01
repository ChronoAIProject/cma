use super::command_revival::command_proof;
use super::create_rollback::cold_startup;
use super::retained_revive_readback::{unreachable_session, unreachable_store};
use super::sandbox_event_kinds::every_kind;
use cma_core_store::sandbox_transactions::aggregate_commit::rules::*;
use cma_core_store::sandbox_transactions::aggregate_commit::{
    aggregate_change, aggregate_error, aggregate_event, aggregate_origin, changed_sandbox,
    is_measured_repair, repair_is_stored, revival_admitted_at, transaction_payer,
    workspace_save_filter, AggregateCalls, AggregateReceipt, Readback, ReadbackResult,
    TransactionPayer,
};
use cma_core_store::sandbox_transactions::launch_repair_receipt::{
    GuardRead, LaunchRepairReceipt, LAUNCH_ADDITIONAL_WORKSPACES, LAUNCH_WORKSPACE_LINEAGE,
    LAUNCH_WORKSPACE_PIN,
};
use cma_core_store::sandbox_transactions::phase_write::TransactionMeasurement;
use cma_core_store::sandbox_transactions::phase_write_rules::{MeasuredOutcome, PhaseResult};
use cma_core_store::sandbox_transactions::repository_failure::rules::SealAnswer;
use cma_core_store::sandbox_transactions::repository_failure::RepositoryFailureCalls;
use cma_core_store::sandbox_transactions::retirement_seal::{RetirementOutcome, RetirementReceipt};
use cma_core_store::sandbox_transactions::sandbox_save::SavedSandbox;
use cma_core_store::sandbox_transactions::ApplyError;
use futures_util::future::BoxFuture;
use layer2_core::ids::{SandboxId, WorkspaceId, WorktreeId};
use layer2_core::sandbox::store::{
    RepositoryPreparationRuntime, SandboxStoreError, SandboxTransaction, SandboxTransactionError,
};
use layer2_core::sandbox::{
    RuntimeBinding, SandboxCredentialSource, SandboxEvent, SandboxEventKind, SandboxOrigin,
    SandboxStatus, TypedFailure, Workspace, WorkspaceStatus, Worktree, WorktreeStatus,
};
use mongodb::bson::{doc, Bson, Document, Timestamp};
use mongodb::ClientSession;
use std::cell::RefCell;
use std::sync::Mutex;
use std::time::{Duration, UNIX_EPOCH};

const AT: &str = "2027-01-01T00:00:00Z";
const SNAPSHOT: Timestamp = Timestamp {
    time: 1,
    increment: 1,
};
const REPAIRED: SandboxEventKind = SandboxEventKind::StatusChanged {
    from: SandboxStatus::Failed,
    to: SandboxStatus::Provisioning,
};

thread_local! {
    static MEASURED: RefCell<Vec<MeasuredOutcome>> = const { RefCell::new(Vec::new()) };
    static PAYERS: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
}

/// Keeps the measured ends of the attempts of one test.
struct Attempt;

impl TransactionMeasurement for Attempt {
    fn finish(self, outcome: MeasuredOutcome) {
        MEASURED.with_borrow_mut(|outcomes| outcomes.push(outcome));
    }
}

fn payer_name(payer: TransactionPayer<'_>) -> &'static str {
    match payer {
        SavePayer::Launch(_) => "launch",
        SavePayer::Command(_) => "command",
        SavePayer::Nobody => "nobody",
    }
}

/// The payer is read once before the transaction, whatever becomes of it.
fn read_payer() -> AggregateCalls<(), (), u8, Attempt> {
    AggregateCalls {
        credit: |_, payer| {
            PAYERS.with_borrow_mut(|read| read.push(payer_name(payer)));
            Box::pin(async { None })
        },
        ..unread()
    }
}

/// Without a server no step of another owner is reached.
fn unread() -> AggregateCalls<(), (), u8, Attempt> {
    AggregateCalls {
        read_sandbox: |_| panic!("no Sandbox was read"),
        read_agent: |_| panic!("no Agent was read"),
        create_owns_workspace: |_, _| panic!("no claim was read"),
        measure: || Attempt,
        credit: |_, _| panic!("no payer was read"),
        repeatable: |_| panic!("no body has failed"),
        save: |_| panic!("no Sandbox is saved"),
        failure: RepositoryFailureCalls {
            operation: |_| panic!("no operation was read"),
            claim: |_| panic!("no operation is claimed"),
            read_sandbox: |_| panic!("no Sandbox was read"),
            read_agent: |_| panic!("no Agent was read"),
            member: |_| None,
            seal: |_, _, _| panic!("nothing is sealed"),
        },
        append_event: |_, _, _, _, _| panic!("no event is written"),
        read_guard: |_, _, _| panic!("no guard was read"),
        read_seal: |_| panic!("no seal was read"),
        await_readback: |readback| Box::pin(async move { Ok(readback.await) }),
    }
}

fn workspace(status: WorkspaceStatus) -> Workspace {
    let mut workspace = super::checkpoint_receipt::workspace();
    workspace.id = WorkspaceId("wks_fixture".into());
    workspace.status = status;
    workspace.resolved_commit = Some("a".repeat(40));
    workspace
}

fn save_workspace(
    workspace: Workspace,
    runtime: Option<RepositoryPreparationRuntime>,
    event: SandboxEventKind,
) -> SandboxTransaction {
    SandboxTransaction::SaveWorkspaceAndAppend {
        repository_runtime: runtime.map(Box::new),
        expected_revision: workspace.revision.saturating_sub(1),
        workspace: Box::new(workspace),
        event_at: AT.into(),
        event,
    }
}

fn is_ready(workspace: &Workspace) -> SandboxEventKind {
    SandboxEventKind::WorkspaceReady {
        workspace_id: workspace.id.clone(),
        resolved_commit: workspace.resolved_commit.clone().unwrap_or_default(),
    }
}

fn ready_workspace() -> SandboxTransaction {
    let workspace = workspace(WorkspaceStatus::Ready);
    let event = is_ready(&workspace);
    save_workspace(workspace, None, event)
}

/// A Sandbox of a Trigger without an operation.
fn save_sandbox(status: SandboxStatus, event: SandboxEventKind) -> SandboxTransaction {
    let mut sandbox = cold_startup().0;
    sandbox.hydrate_operation_lease(None);
    sandbox.origin = SandboxOrigin::Trigger {
        launch_id: "launch".into(),
    };
    sandbox.status = status;
    sandbox.credential.delivered = true;
    SandboxTransaction::SaveSandboxAndAppend {
        command_revival: None,
        released_runtime: None,
        expected_revision: sandbox.revision.saturating_sub(1),
        sandbox: Box::new(sandbox),
        event_at: AT.into(),
        event,
    }
}

fn children() -> SandboxTransaction {
    let agent = cold_startup().1.agent;
    let worktree = Worktree {
        id: WorktreeId(agent.worktree_id.as_str().into()),
        workspace_id: agent.workspace_id.clone(),
        sandbox_id: agent.sandbox_id.clone(),
        owner: agent.owner.clone(),
        name: "fixture-1".into(),
        path: "/home/cma/fixture-1".into(),
        branch: "main".into(),
        base_commit: "a".repeat(40),
        status: WorktreeStatus::Creating,
        agent_id: Some(agent.id.clone()),
        revision: 1,
    };
    SandboxTransaction::CreateWorktreeAndAgent {
        worktree: Box::new(worktree),
        agent: Box::new(agent),
        event_at: AT.into(),
        event: REPAIRED,
    }
}

fn event() -> SandboxEvent {
    SandboxEvent {
        sandbox_id: cold_startup().0.id,
        seq: 2,
        appended_at: AT.into(),
        kind: REPAIRED,
    }
}

fn seal() -> RetirementOutcome {
    let sandbox = cold_startup().0;
    RetirementOutcome::Sealed(RetirementReceipt {
        sandbox_id: sandbox.id,
        owner: sandbox.owner,
        op_id: "retire".into(),
        op_fence: 3,
        accepted_at_ms: 5,
    })
}

fn unresolved(result: &ReadbackResult) -> Option<&str> {
    match result {
        Err(SandboxTransactionError::Unresolved(text)) => Some(text),
        _ => None,
    }
}

fn moved(from: SandboxStatus, to: SandboxStatus) -> SandboxEventKind {
    SandboxEventKind::StatusChanged { from, to }
}

#[test]
fn a_commit_wakes_only_who_has_work() {
    use SandboxStatus::{Active, Paused, Provisioning};
    let woken = |transaction: &SandboxTransaction, sealed| {
        let wakes = commit_wakes(aggregate_change(transaction), sealed);
        (wakes.sandbox, wakes.agents, wakes.workspaces)
    };
    let quiet = (false, false, false);
    assert_eq!(woken(&children(), false), quiet);
    // The Agent names the Sandbox, also when its worktree names another one.
    let mut mixed = children();
    let SandboxTransaction::CreateWorktreeAndAgent {
        agent, worktree, ..
    } = &mut mixed
    else {
        unreachable!()
    };
    agent.sandbox_id = SandboxId("sbx_agent".into());
    worktree.sandbox_id = SandboxId("sbx_worktree".into());
    assert_eq!(changed_sandbox(&mixed), SandboxId("sbx_agent".into()));

    let started = save_sandbox(Active, moved(Provisioning, Active));
    assert_eq!(woken(&started, false), (false, true, true));
    let named = changed_sandbox(&started);
    for transaction in [
        save_sandbox(Active, moved(Active, Active)),
        save_sandbox(Paused, moved(Provisioning, Active)),
        save_sandbox(Provisioning, REPAIRED),
    ] {
        assert_eq!(woken(&transaction, false), quiet);
    }
    let SandboxTransaction::SaveSandboxAndAppend { mut sandbox, .. } = started else {
        unreachable!()
    };
    assert_eq!(named, sandbox.id);
    sandbox.credential.delivered = false;
    let keyless = SandboxTransaction::SaveSandboxAndAppend {
        command_revival: None,
        released_runtime: None,
        expected_revision: 1,
        sandbox,
        event_at: AT.into(),
        event: moved(Provisioning, Active),
    };
    assert_eq!(woken(&keyless, false), quiet);

    let working = SandboxTransaction::SaveSandboxAndAppend {
        command_revival: None,
        released_runtime: None,
        expected_revision: 1,
        sandbox: Box::new(cold_startup().0),
        event_at: AT.into(),
        event: REPAIRED,
    };
    assert_eq!(woken(&working, false), (true, false, false));

    let ready = ready_workspace();
    assert_eq!(woken(&ready, false), (false, true, false));
    assert_eq!(woken(&ready, true), (true, true, false));
    assert_eq!(
        changed_sandbox(&ready),
        workspace(WorkspaceStatus::Ready).sandbox_id
    );
    let runtime = RepositoryPreparationRuntime {
        binding: RuntimeBinding {
            boot_id: None,
            runtime_id: "runtime".into(),
            runtime_version: "image".into(),
            provision_generation: Some(3),
            bound_at: AT.into(),
        },
        generation: 3,
        key_generation: 1,
    };
    let failed = workspace(WorkspaceStatus::Failed);
    let event = SandboxEventKind::WorkspaceFailed {
        workspace_id: failed.id.clone(),
        failure: TypedFailure {
            class: "clone".into(),
            detail: "refused".into(),
        },
    };
    let reported = save_workspace(failed.clone(), Some(runtime), event.clone());
    assert_eq!(woken(&reported, false), (true, false, false));
    assert_eq!(woken(&save_workspace(failed, None, event), false), quiet);
}

#[test]
fn only_a_launch_repair_is_measured() {
    use SandboxStatus::{Active, Failed, Paused, Provisioning};
    assert!(is_measured_repair(&save_sandbox(Provisioning, REPAIRED)));
    for transaction in [
        save_sandbox(Failed, REPAIRED),
        save_sandbox(Provisioning, moved(Paused, Provisioning)),
        save_sandbox(Provisioning, moved(Failed, Active)),
        ready_workspace(),
        children(),
    ] {
        assert!(!is_measured_repair(&transaction));
    }
    let again = AggregateEvent::StatusChanged {
        from: Failed,
        to: Provisioning,
    };
    for (origin, measured) in [
        (AggregateOrigin::Trigger, true),
        (AggregateOrigin::Manual, false),
        (AggregateOrigin::Lifecycle, false),
    ] {
        assert_eq!(repair_is_measured(origin, Provisioning, again), measured);
        for event in [AggregateEvent::Other, AggregateEvent::WorkspaceReady] {
            assert!(!repair_is_measured(origin, Provisioning, event));
        }
    }
}

#[tokio::test]
async fn a_save_reads_one_payer() {
    let proof = command_proof().await;
    let save = |event, named: bool| {
        let mut transaction = save_sandbox(SandboxStatus::Provisioning, event);
        if let SandboxTransaction::SaveSandboxAndAppend {
            command_revival, ..
        } = &mut transaction
        {
            *command_revival = named.then(|| proof.clone());
        }
        transaction
    };
    let revived = || moved(SandboxStatus::Paused, SandboxStatus::Provisioning);
    for (transaction, payer) in [
        // The repair of a launch comes first, also when a command has its proof.
        (save(REPAIRED, true), "launch"),
        (save(REPAIRED, false), "launch"),
        (save(revived(), true), "command"),
        (save(revived(), false), "nobody"),
        (ready_workspace(), "nobody"),
        (children(), "nobody"),
    ] {
        assert_eq!(payer_name(transaction_payer(&transaction)), payer);
    }
    // The launch names its own Sandbox and the revision before this save.
    let repair = save(REPAIRED, true);
    let SavePayer::Launch((sandbox, before)) = transaction_payer(&repair) else {
        panic!("the repair names its launch");
    };
    assert_eq!(
        (&sandbox.id, before),
        (
            &changed_sandbox(&repair),
            sandbox.revision.saturating_sub(1)
        )
    );
    let command = save(revived(), true);
    let SavePayer::Command(named) = transaction_payer(&command) else {
        panic!("the save names its command");
    };
    assert!(std::ptr::eq(named, &*proof));
}

#[test]
fn every_stored_origin_keeps_its_meaning() {
    let trigger = SandboxOrigin::Trigger {
        launch_id: "launch".into(),
    };
    let lifecycle = SandboxOrigin::Lifecycle {
        operation_id: "launch".into(),
    };
    // The same repair, asked for by each origin.
    for (origin, named, measured) in [
        (SandboxOrigin::Manual, AggregateOrigin::Manual, false),
        (lifecycle, AggregateOrigin::Lifecycle, false),
        (trigger, AggregateOrigin::Trigger, true),
    ] {
        assert_eq!(aggregate_origin(&origin), named);
        let mut repair = save_sandbox(SandboxStatus::Provisioning, REPAIRED);
        let SandboxTransaction::SaveSandboxAndAppend { sandbox, .. } = &mut repair else {
            unreachable!()
        };
        sandbox.origin = origin;
        assert_eq!(is_measured_repair(&repair), measured, "{named:?}");
    }
}

#[test]
fn every_stored_event_keeps_its_meaning() {
    use SandboxStatus::{Active, Provisioning};
    let wakes_agents = |transaction: &SandboxTransaction| {
        commit_wakes(aggregate_change(transaction), false).agents
    };
    let started = AggregateEvent::StatusChanged {
        from: Provisioning,
        to: Active,
    };
    assert_eq!(aggregate_event(&moved(Provisioning, Active)), started);
    let ready = workspace(WorkspaceStatus::Ready);
    assert_eq!(
        aggregate_event(&is_ready(&ready)),
        AggregateEvent::WorkspaceReady
    );

    // A ready Workspace wakes its Agents only with its own event, and a started
    // Sandbox only with the change to active.
    for event in every_kind() {
        let named = aggregate_event(&event);
        assert_eq!(
            wakes_agents(&save_workspace(ready.clone(), None, event.clone())),
            named == AggregateEvent::WorkspaceReady,
            "{event:?}"
        );
        assert_eq!(
            wakes_agents(&save_sandbox(Active, event)),
            named == started,
            "{named:?}"
        );
    }

    // The event alone does not make any other Workspace ready.
    for status in [
        WorkspaceStatus::Preparing,
        WorkspaceStatus::Removing,
        WorkspaceStatus::Failed,
        WorkspaceStatus::Removed,
    ] {
        let unready = workspace(status);
        let event = is_ready(&unready);
        assert!(
            !wakes_agents(&save_workspace(unready, None, event)),
            "{status:?}"
        );
    }
}

#[test]
fn a_refusal_is_not_repeated() {
    assert_eq!(
        body_failure(None::<u8>, |_| panic!("a refusal has no driver error")),
        PhaseResult::Refused
    );
    for transient in [true, false] {
        assert_eq!(
            body_failure(Some(7_u8), |error| {
                assert_eq!(error, 7);
                transient
            }),
            PhaseResult::WriteFailed { transient }
        );
    }
}

#[test]
fn a_new_row_is_confirmed_as_it_was_written() {
    assert!(row_is_stored(Some(&1), &1, |stored, written| stored == written));
    assert!(!row_is_stored(Some(&2), &1, |stored, written| stored == written));
    assert!(!row_is_stored(None, &1, |_, _| panic!("no row was read")));
}

#[test]
fn a_sent_commit_stays_unresolved() {
    for result in [PhaseResult::CommitUnknown, PhaseResult::CommitFailed] {
        assert!(matches!(
            aggregate_error(result, "lost"),
            SandboxTransactionError::Unresolved(text) if text == "lost"
        ));
    }
    for result in [
        PhaseResult::StartFailed { transient: false },
        PhaseResult::WriteFailed { transient: false },
        PhaseResult::Refused,
    ] {
        assert!(matches!(
            aggregate_error(result, "lost"),
            SandboxTransactionError::Store(SandboxStoreError::Unavailable(text)) if text == "lost"
        ));
    }
}

#[test]
fn only_a_new_seal_wakes_the_sandbox() {
    assert!(seal_wakes(Some(SealAnswer::Sealed)));
    assert!(!seal_wakes(Some(SealAnswer::Replayed)));
    assert!(!seal_wakes(Some(SealAnswer::Retired(AT))));
    assert!(!seal_wakes(None));
}

#[test]
fn a_readback_needs_every_part() {
    use FoundPart as Found;
    use ReadbackNext as Next;
    for (part, next) in [
        (Found::Repair(true), Next::Command),
        (Found::Repair(false), Next::Missing),
        (Found::Command(true), Next::Rows),
        (Found::Command(false), Next::Missing),
        (Found::Rows(true), Next::Event),
        (Found::Rows(false), Next::Missing),
        (Found::Seal(true), Next::Confirmed),
        (Found::Seal(false), Next::Missing),
    ] {
        assert_eq!(readback_next(part), next);
    }
    for (found, sealed, next) in [
        (true, false, Next::Confirmed),
        (true, true, Next::Seal),
        (false, false, Next::Missing),
        (false, true, Next::Missing),
    ] {
        assert_eq!(readback_next(Found::Event { found, sealed }), next);
    }
}

#[test]
fn a_workspace_is_saved_at_its_own_revision() {
    fn revision(filter: &Document) -> Option<i64> {
        filter.get_i64("revision").ok().or_else(|| {
            filter
                .get_array("$and")
                .ok()?
                .iter()
                .filter_map(Bson::as_document)
                .find_map(revision)
        })
    }
    assert_eq!(
        revision(&workspace_save_filter(4, "wks_fixture").unwrap()),
        Some(4)
    );
    assert!(matches!(
        workspace_save_filter(u64::MAX, "wks_fixture"),
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));
}

#[test]
fn a_revival_before_the_epoch_is_refused() {
    assert_eq!(
        revival_admitted_at(1_500).unwrap(),
        UNIX_EPOCH + Duration::from_millis(1_500)
    );
    assert!(matches!(
        revival_admitted_at(-1),
        Err(SandboxStoreError::InvalidTransaction(
            "invalid revival time"
        ))
    ));
}

#[tokio::test]
async fn an_invalid_aggregate_starts_no_transaction() {
    let workspace = workspace(WorkspaceStatus::Failed);
    let event = is_ready(&workspace);
    let refused = unreachable_store()
        .await
        .commit_aggregate(&(), save_workspace(workspace, None, event), unread())
        .await;
    assert!(matches!(
        refused,
        Err(SandboxTransactionError::Store(
            SandboxStoreError::InvalidTransaction("workspace state and event disagree")
        ))
    ));
    assert!(MEASURED.take().is_empty());
}

#[tokio::test]
async fn a_transaction_that_never_starts_writes_no_aggregate() {
    let store = unreachable_store().await;
    let result = store
        .commit_aggregate(&(), ready_workspace(), read_payer())
        .await;
    assert!(matches!(
        result,
        Err(SandboxTransactionError::Aborted(_) | SandboxTransactionError::Store(_))
    ));
    assert!(MEASURED.take().is_empty());

    let repair = save_sandbox(SandboxStatus::Provisioning, REPAIRED);
    assert_eq!(PAYERS.take(), ["nobody"]);
    let result = store.commit_aggregate(&(), repair, read_payer()).await;
    assert_eq!(PAYERS.take(), ["launch"]);
    assert!(matches!(
        result,
        Err(SandboxTransactionError::Aborted(_) | SandboxTransactionError::Store(_))
    ));
    let outcomes = MEASURED.take();
    assert!(!outcomes.is_empty() && outcomes.len() <= 5);
    assert!(outcomes.iter().all(|outcome| matches!(
        outcome,
        MeasuredOutcome::Unconfirmed | MeasuredOutcome::Aborted
    )));
}

#[tokio::test]
async fn rows_that_differ_need_no_event() {
    let (_, store, mut session) = unreachable_session().await;
    assert!(matches!(
        store
            .event_after_rows(&mut session, false, &event(), Some(seal()))
            .await,
        Ok(Readback::Missing)
    ));
    assert!(matches!(
        store
            .event_after_rows(&mut session, true, &event(), None)
            .await,
        Err(SandboxStoreError::Unavailable(_))
    ));
}

#[tokio::test]
async fn a_create_receipt_checks_both_rows_and_the_event_on_one_snapshot() {
    use super::mongo_peer::{batch, Peer};
    use cma_core_store::sandbox_storage::agent_records::{
        agent_document, read_agent, AgentRowRepairs,
    };
    use cma_core_store::sandbox_storage::event_records::event_document;
    use cma_core_store::worktrees::worktree_document;
    use cma_core_store::CoreStore;

    let transaction = children();
    let SandboxTransaction::CreateWorktreeAndAgent {
        worktree, agent, ..
    } = &transaction
    else {
        unreachable!();
    };
    let mut changed_worktree = worktree.as_ref().clone();
    changed_worktree.revision += 1;
    let mut changed_agent = agent.as_ref().clone();
    changed_agent.revision += 1;
    let calls = AggregateCalls {
        read_agent: |row| {
            read_agent(
                row,
                AgentRowRepairs {
                    bind_first_message: |_, _| Ok(()),
                    settle_purged_first_message: |_, _| {},
                },
            )
        },
        ..unread()
    };

    for (stored_worktree, stored_agent, event_reply, confirmed) in [
        (worktree.as_ref(), agent.as_ref(), Some(true), true),
        (&changed_worktree, agent.as_ref(), None, false),
        (worktree.as_ref(), &changed_agent, None, false),
        (worktree.as_ref(), agent.as_ref(), Some(false), false),
    ] {
        let mut replies = vec![
            batch("worktrees", [worktree_document(stored_worktree).unwrap()]),
            batch("agents", [agent_document(stored_agent).unwrap()]),
        ];
        if let Some(found) = event_reply {
            replies.push(batch(
                "sandbox_events",
                found.then(|| event_document(&event()).unwrap()),
            ));
        }
        let peer = Peer::start(replies).await;
        let store = CoreStore::new(peer.client.database("peer"));
        let result = store
            .read_aggregate_back(
                &(),
                &transaction,
                AggregateReceipt::Children(event()),
                SNAPSHOT,
                &calls,
            )
            .await
            .unwrap();
        match (confirmed, result) {
            (true, Readback::Confirmed(None)) | (false, Readback::Missing) => {}
            _ => panic!("the readback disagreed with the stored evidence"),
        }
        let commands = peer.commands();
        let collections = ["worktrees", "agents", "sandbox_events"];
        let expected = if event_reply.is_some() { 3 } else { 2 };
        assert_eq!(commands.len(), expected);
        let session = commands[0].get_document("lsid").unwrap();
        for (command, collection) in commands.iter().zip(collections) {
            assert_eq!(command.get_str("find").unwrap(), collection);
            assert_eq!(command.get_document("lsid").unwrap(), session);
            let concern = command.get_document("readConcern").unwrap();
            assert_eq!(concern.get_str("level").unwrap(), "snapshot");
            assert_eq!(concern.get_timestamp("atClusterTime").unwrap(), SNAPSHOT);
        }
    }
}

#[tokio::test]
async fn an_unanswered_readback_confirms_nothing() {
    let store = unreachable_store().await;
    let sandbox = save_sandbox(SandboxStatus::Active, REPAIRED);
    let saved = SavedSandbox {
        event: event(),
        revival: None,
        repair: None,
    };
    for (transaction, receipt) in [
        (children(), AggregateReceipt::Children(event())),
        (sandbox, AggregateReceipt::Sandbox(Box::new(saved))),
        (
            ready_workspace(),
            AggregateReceipt::Workspace(event(), Some(seal())),
        ),
    ] {
        let found = store
            .read_aggregate_back(&(), &transaction, receipt, SNAPSHOT, &unread())
            .await;
        assert!(matches!(found, Err(SandboxStoreError::Unavailable(_))));
    }
    let foreign = store
        .read_aggregate_back(
            &(),
            &children(),
            AggregateReceipt::Workspace(event(), None),
            SNAPSHOT,
            &unread(),
        )
        .await;
    assert!(matches!(
        foreign,
        Err(SandboxStoreError::Corrupt(text))
            if text == "transaction receipt kind does not match its command"
    ));
}

/// Gives every guard read the same answer and keeps the guards it was asked for.
struct Guards {
    asked: Mutex<Vec<u8>>,
    answer: fn() -> GuardRead,
}

fn answered<'a>(
    store: &'a Guards,
    _: &'a mut ClientSession,
    guard: &'a u8,
) -> BoxFuture<'a, GuardRead> {
    store.asked.lock().unwrap().push(*guard);
    Box::pin(async move { (store.answer)() })
}

#[tokio::test]
async fn a_stored_repair_reads_its_guard_for_a_managed_credential_only() {
    let (_, _, mut session) = unreachable_session().await;
    let issued = doc! {
        "op_lease": {"op_id": "repair"},
        "shard_id": 5_i32,
        "owner_epoch": 7_i64,
        "runtime_generation": 3_i64,
        "op_quiescence_target": {"kind": "allocation"},
        "op_attempt": 0_i64,
        LAUNCH_WORKSPACE_PIN: {"id": "default"},
        LAUNCH_WORKSPACE_LINEAGE: {"op_id": "create", "originating_fence": 1_i64},
        LAUNCH_ADDITIONAL_WORKSPACES: [{"id": "extra"}],
    };
    let mut other = issued.clone();
    other.insert("owner_epoch", 8_i64);
    let mut managed = cold_startup().0;
    managed.credential.source = SandboxCredentialSource::Managed;
    let mut provided = managed.clone();
    provided.credential.source = SandboxCredentialSource::Provided {
        key_sha256: "a".repeat(64),
    };
    let pending: fn() -> GuardRead = || GuardRead::Stored(doc! {"status": "guard_pending"});
    let settled: fn() -> GuardRead = || GuardRead::Stored(doc! {"status": "settled"});
    let refused: fn() -> GuardRead = || GuardRead::Refused;
    let (exact, asked) = (Some(&issued), vec![7_u8]);
    for (row, sandbox, guard, answer, expected, reads) in [
        (exact, &managed, Some(7), pending, true, asked.clone()),
        (exact, &managed, Some(7), settled, false, asked.clone()),
        (exact, &managed, Some(7), refused, false, asked.clone()),
        (exact, &managed, None, pending, false, vec![]),
        (exact, &provided, None, pending, true, vec![]),
        (exact, &provided, Some(7), pending, false, vec![]),
        (Some(&other), &managed, Some(7), pending, false, vec![]),
        (None, &managed, Some(7), pending, false, vec![]),
    ] {
        let guards = Guards {
            asked: Mutex::default(),
            answer,
        };
        let repair = LaunchRepairReceipt::capture(&issued)
            .unwrap()
            .with_guard(guard);
        let stored =
            repair_is_stored(&guards, &mut session, (row, sandbox), &repair, answered).await;
        assert_eq!(stored.unwrap(), expected);
        assert_eq!(guards.asked.into_inner().unwrap(), reads);
    }
    let unanswered = Guards {
        asked: Mutex::default(),
        answer: || GuardRead::Driver(mongodb::error::Error::custom("no answer")),
    };
    let repair = LaunchRepairReceipt::capture(&issued)
        .unwrap()
        .with_guard(Some(7));
    let failed = repair_is_stored(
        &unanswered,
        &mut session,
        (exact, &managed),
        &repair,
        answered,
    )
    .await;
    assert!(matches!(failed, Err(SandboxStoreError::Unavailable(_))));
}

#[tokio::test]
async fn a_missed_bound_keeps_the_error_of_the_commit() {
    let store = unreachable_store().await;
    let written = || {
        (
            ready_workspace(),
            AggregateReceipt::Workspace(event(), None),
        )
    };
    let calls = AggregateCalls {
        await_readback: |_| Box::pin(async { Err("the bound was missed".into()) }),
        ..unread()
    };
    let missed = store
        .confirm_aggregate(&(), written(), SNAPSHOT, "reply lost".into(), calls)
        .await;
    assert_eq!(
        unresolved(&missed),
        Some("the bound was missed; ambiguous commit: reply lost")
    );
    let unanswered = store
        .confirm_aggregate(&(), written(), SNAPSHOT, "reply lost".into(), unread())
        .await;
    assert!(unresolved(&unanswered).is_some());
}

#[test]
fn both_children_are_stored_as_written() {
    let stored = |worktree: Option<u8>, agent: Option<u8>| {
        let mut compared = 0;
        let both = child_rows_are_stored(
            (worktree.as_ref(), &1),
            |left, right| left == right,
            (agent.as_ref(), &2),
            |left, right| {
                compared += 1;
                left == right
            },
        );
        (both, compared)
    };
    assert_eq!(stored(Some(1), Some(2)), (true, 1));
    assert_eq!(stored(Some(1), Some(1)), (false, 1));
    assert_eq!(stored(Some(1), None), (false, 0));
    assert_eq!(stored(Some(2), Some(2)), (false, 0));
    assert_eq!(stored(None, Some(2)), (false, 0));
}

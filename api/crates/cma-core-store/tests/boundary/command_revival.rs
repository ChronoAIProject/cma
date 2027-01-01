use super::retained_provider_readback::retained_native_home;
use super::retained_revive_readback::unreachable_session;
use cma_core_store::agent_commands;
use cma_core_store::sandbox_transactions::command_revival::{
    acknowledged_tombstones, command_error, requested_tombstones, require_current_revival,
    revival_member, stage_command_revival, tombstone_error, CommandRevivalCalls,
    CommandReviveStageCalls, RevivalReceipt,
};
use cma_core_store::sandbox_transactions::command_revival_rules::{
    revival_is_confirmed, revival_needs_member, revival_proof_holds, revival_receipt_is_left,
};
use cma_core_store::sandbox_transactions::sandbox_save::SandboxSave;
use cma_core_store::sandbox_transactions::ApplyError;
use cma_core_store::workspace_admission_retry::ApplyError as WorkspaceError;
use cma_core_store::workspace_directory_tombstones::DirTombstone;
use layer2_core::ids::AgentCommandId;
use layer2_core::resource_access::{ResourceAccessSnapshot, MAX_MEMBERSHIP_AGE};
use layer2_core::sandbox::agent_io::{CommandLedgerError, CommandRevivalAuthorization};
use layer2_core::sandbox::command_test_support::{caller, execution_fixture, queue};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{SandboxStoreError, SandboxTransaction};
use layer2_core::sandbox::{
    RuntimeBinding, Sandbox, SandboxEventKind, SandboxHomeRecovery, SandboxStatus,
};
use layer2_core::SandboxId;
use mongodb::bson::doc;
use std::sync::{Arc, Mutex};

fn conflicts<T>(result: &Result<T, ApplyError>) -> bool {
    matches!(result, Err(ApplyError::Domain(SandboxStoreError::Conflict)))
}

fn ledger_error(error: CommandLedgerError) -> SandboxStoreError {
    SandboxStoreError::Corrupt(error.to_string())
}

/// A command that waits for its paused Sandbox, with the proof of its owner.
struct Waiting {
    proof: Arc<CommandRevivalAuthorization>,
    /// The resources as the transaction of the revival reads them.
    snapshot: ResourceAccessSnapshot,
    steps: Mutex<Vec<&'static str>>,
}

impl Waiting {
    async fn new() -> Self {
        let (store, access, _, agent) = execution_fixture(MAX_MEMBERSHIP_AGE).await;
        let command = queue(&store, &agent, "owner", "waiting").await;
        let proof = access
            .authorize_personal_command_revival(&caller("owner", true), &command)
            .await
            .unwrap();
        let mut snapshot = proof.current_snapshot().await.unwrap();
        pause(&mut snapshot.lineage.sandbox);
        Self {
            proof,
            snapshot,
            steps: Mutex::default(),
        }
    }

    fn took(&self, step: &'static str) {
        self.steps.lock().unwrap().push(step);
    }

    fn taken(&self) -> Vec<&'static str> {
        std::mem::take(&mut *self.steps.lock().unwrap())
    }
}

/// The proof of a command that waits for its Sandbox.
pub(super) async fn command_proof() -> Arc<CommandRevivalAuthorization> {
    Waiting::new().await.proof
}

/// Pause a Sandbox and retain its Home and runtime.
fn pause(sandbox: &mut Sandbox) {
    let home = retained_native_home(sandbox.id.as_str());
    let home_identity = home.attachment().unwrap().identity().unwrap();
    sandbox.status = SandboxStatus::Paused;
    sandbox.runtime = None;
    sandbox.lifecycle.home = Some(Box::new(home));
    sandbox.lifecycle.runtime_generation_high_water = 1;
    sandbox.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
        home_identity,
        source_generation: 1,
        resume_pause: None,
    }));
    sandbox.lifecycle.suspended_runtime = Some(Box::new(RuntimeBinding {
        boot_id: Some("a".repeat(32)),
        runtime_id: "runtime".into(),
        runtime_version: "image".into(),
        provision_generation: Some(1),
        bound_at: "2026-09-05T00:00:00Z".into(),
    }));
    sandbox.revision += 1;
    sandbox.validate().unwrap();
}

/// The revival that a command plans for this Sandbox on one member.
fn revived(current: &Sandbox, at: &str, member: &str) -> Sandbox {
    let seconds = layer2_core::seconds_from_rfc3339(at).unwrap();
    let lease = ActiveOpLease::successor(
        current.operation_lease(),
        format!("{}:command-revival:{}", current.id, current.revision),
        MajorOpKind::ReviveSandbox,
        member.into(),
        i64::try_from(seconds).unwrap() * 1_000,
    )
    .unwrap();
    let mut next = current.clone();
    next.begin_revive(at.into(), lease).unwrap();
    next.lifecycle.runtime_generation_high_water += 1;
    next
}

const REVIVED: SandboxEventKind = SandboxEventKind::StatusChanged {
    from: SandboxStatus::Paused,
    to: SandboxStatus::Reviving,
};

fn save<'a>(
    proof: Option<&'a CommandRevivalAuthorization>,
    sandbox: &'a Sandbox,
    at: &'a str,
) -> SandboxSave<'a> {
    SandboxSave {
        command_revival: proof,
        released_runtime: None,
        expected_revision: sandbox.revision - 1,
        sandbox,
        event_at: at,
        event: &REVIVED,
        credit: None,
    }
}

fn calls() -> CommandRevivalCalls<Waiting> {
    CommandRevivalCalls {
        fence_binding: |waiting, _, _| {
            waiting.took("binding");
            Box::pin(async { Ok(()) })
        },
        read_access: |waiting, _, _| {
            waiting.took("access");
            Box::pin(async move { Ok(waiting.snapshot.clone()) })
        },
        is_routed: |_| true,
        placed_member: |waiting, id| {
            assert_eq!(id, &waiting.snapshot.lineage.sandbox.id);
            waiting.took("member");
            Ok("member".into())
        },
        check_credit: |_, _, _, _| panic!("no payer is judged before the command is read"),
        append_audit: |_, _, _| panic!("no command was read"),
        ledger_error,
    }
}

fn unasked(_: &SandboxId) -> Result<String, SandboxStoreError> {
    panic!("no member is needed")
}

#[test]
fn only_a_paused_sandbox_needs_a_member() {
    assert!(revival_needs_member(SandboxStatus::Paused, true));
    assert!(!revival_needs_member(SandboxStatus::Paused, false));
    assert!(!revival_needs_member(SandboxStatus::Reviving, true));

    let mut sandbox = super::legacy_receipts::sandbox("sbx-revival");
    sandbox.status = SandboxStatus::Paused;
    let named = revival_member(&sandbox, true, |id| Ok(format!("member of {id}")));
    assert_eq!(named.unwrap().unwrap(), "member of sbx-revival");
    let unplaced = revival_member(&sandbox, true, |_| {
        Err(SandboxStoreError::Unavailable("placement".into()))
    });
    assert!(matches!(unplaced, Err(SandboxStoreError::Unavailable(_))));
    assert_eq!(revival_member(&sandbox, false, unasked).unwrap(), None);
    sandbox.status = SandboxStatus::Active;
    assert_eq!(revival_member(&sandbox, true, unasked).unwrap(), None);
}

#[test]
fn a_receipt_is_left_on_one_command() {
    assert!(revival_receipt_is_left(1, 1));
    for (matched, modified) in [(0, 0), (1, 0), (2, 1), (2, 2)] {
        assert!(!revival_receipt_is_left(matched, modified));
    }
}

#[test]
fn a_receipt_names_its_command_and_revision() {
    let mut sandbox = super::legacy_receipts::sandbox("sbx-revival");
    sandbox.revision = 4;
    let id = AgentCommandId::generate();
    let receipt = RevivalReceipt::new(&sandbox, id.clone());
    assert_eq!(receipt, RevivalReceipt::new(&sandbox, id.clone()));
    let filter = receipt.filter();
    let marker = filter.get_str("last_command_revival").unwrap();
    assert_eq!(
        filter,
        doc! { "_id": id.as_str(), "last_command_revival": marker }
    );
    let (read, update) = receipt.write(7).ok().unwrap();
    assert_eq!(read, doc! { "_id": id.as_str(), "revision": 7_i64 });
    assert_eq!(
        update,
        doc! {
            "$set": { "last_command_revival": marker },
            "$inc": { "command_revival_write_serial": 1_i64 },
        }
    );
    assert!(conflicts(&receipt.write(u64::MAX)));
    // Another revision or command leaves another receipt.
    let mut later = sandbox.clone();
    later.revision = 5;
    assert_ne!(receipt, RevivalReceipt::new(&later, id));
    let other = RevivalReceipt::new(&sandbox, AgentCommandId::generate());
    assert_ne!(receipt.filter(), other.filter());
}

#[tokio::test]
async fn a_revival_is_checked_before_its_command_is_read() {
    let (_database, store, mut session) = unreachable_session().await;
    let waiting = Waiting::new().await;
    let current = &waiting.snapshot.lineage.sandbox;
    let at = layer2_core::now_rfc3339();
    let next = revived(current, &at, "member");
    // A save without a command asks nobody.
    let bare = store
        .fence_command_revival(&waiting, &mut session, save(None, &next, &at), calls())
        .await;
    assert!(matches!(bare, Ok(None)));
    assert!(waiting.taken().is_empty());

    let proof = Some(&*waiting.proof);
    let refused_binding = CommandRevivalCalls {
        fence_binding: |waiting: &Waiting, _, _| {
            waiting.took("binding");
            Box::pin(async { Err(ApplyError::Domain(SandboxStoreError::Conflict)) })
        },
        ..calls()
    };
    let refused = store
        .fence_command_revival(
            &waiting,
            &mut session,
            save(proof, &next, &at),
            refused_binding,
        )
        .await;
    assert!(conflicts(&refused));
    assert_eq!(waiting.taken(), ["binding"]);

    // The proof refuses resources that changed since it was given.
    let changed_access = CommandRevivalCalls {
        read_access: |waiting: &Waiting, _, _| {
            waiting.took("access");
            let mut changed = waiting.snapshot.clone();
            changed.lineage.sandbox.profile.revision += 1;
            Box::pin(async move { Ok(changed) })
        },
        ..calls()
    };
    let refused = store
        .fence_command_revival(
            &waiting,
            &mut session,
            save(proof, &next, &at),
            changed_access,
        )
        .await;
    assert!(conflicts(&refused));
    assert_eq!(waiting.taken(), ["binding", "access"]);

    // A revival on another member is not the planned one.
    let foreign = revived(current, &at, "other");
    let refused = store
        .fence_command_revival(&waiting, &mut session, save(proof, &foreign, &at), calls())
        .await;
    assert!(conflicts(&refused));
    assert_eq!(waiting.taken(), ["binding", "access", "member"]);
}

#[tokio::test]
async fn an_unanswered_command_is_no_revival() {
    let (_database, store, mut session) = unreachable_session().await;
    let waiting = Waiting::new().await;
    let at = layer2_core::now_rfc3339();
    let next = revived(&waiting.snapshot.lineage.sandbox, &at, "member");
    let unread = store
        .fence_command_revival(
            &waiting,
            &mut session,
            save(Some(&waiting.proof), &next, &at),
            calls(),
        )
        .await;
    assert!(matches!(unread, Err(ApplyError::Driver(_))));
    assert_eq!(waiting.taken(), ["binding", "access", "member"]);
}

#[tokio::test]
async fn a_save_without_a_command_needs_no_receipt() {
    assert!(revival_is_confirmed(None));
    assert!(revival_is_confirmed(Some(true)));
    assert!(!revival_is_confirmed(Some(false)));

    let (_database, store, mut session) = unreachable_session().await;
    let bare = store.confirm_command_revival(&mut session, None).await;
    assert!(bare.unwrap());
    let sandbox = super::legacy_receipts::sandbox("sbx-revival");
    let receipt = RevivalReceipt::new(&sandbox, AgentCommandId::generate());
    let unread = store
        .confirm_command_revival(&mut session, Some(&receipt))
        .await;
    assert!(matches!(
        unread,
        Err(SandboxStoreError::Unavailable(text))
            if text == "command revival reconciliation is unavailable"
    ));
}

#[tokio::test]
async fn a_command_is_parked_behind_its_staged_revival() {
    let (_database, _store, mut session) = unreachable_session().await;
    let waiting = Waiting::new().await;
    let current = &waiting.snapshot.lineage.sandbox;
    let at = layer2_core::now_rfc3339();
    let next = revived(current, &at, "member");
    let row = doc! { "_id": current.id.as_str() };
    let calls = || CommandReviveStageCalls::<Waiting> {
        stage_revive: |waiting, _, (current, row), next| {
            assert_eq!(row.get_str("_id").unwrap(), current.id.as_str());
            assert_eq!(next.revision, current.revision + 1);
            waiting.took("stage");
            Box::pin(async { Ok(()) })
        },
        park_command: |waiting, _, (id, lease), command| {
            assert_eq!(id, &waiting.snapshot.lineage.sandbox.id);
            assert_eq!(lease.op_kind, MajorOpKind::ReviveSandbox);
            assert_eq!(&command, waiting.proof.command());
            waiting.took("park");
            Box::pin(async { Ok(()) })
        },
    };
    let proof = &waiting.proof;
    let staged = stage_command_revival(
        &waiting,
        &mut session,
        (current, &row),
        &next,
        proof,
        calls(),
    );
    assert!(staged.await.is_ok());
    assert_eq!(waiting.taken(), ["stage", "park"]);
    // Without a running operation there is nothing to wait for.
    let mut idle = next.clone();
    idle.hydrate_operation_lease(None);
    let refused = stage_command_revival(
        &waiting,
        &mut session,
        (current, &row),
        &idle,
        proof,
        calls(),
    );
    assert!(conflicts(&refused.await));
    assert_eq!(waiting.taken(), ["stage"]);
    let unstaged = CommandReviveStageCalls {
        stage_revive: |_: &Waiting, _, _, _| {
            Box::pin(async { Err(ApplyError::Domain(SandboxStoreError::Conflict)) })
        },
        ..calls()
    };
    let refused = stage_command_revival(
        &waiting,
        &mut session,
        (current, &row),
        &next,
        proof,
        unstaged,
    );
    assert!(conflicts(&refused.await));
    assert!(waiting.taken().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_commit_needs_a_current_proof() {
    assert!(revival_proof_holds(Some(Ok::<(), ()>(()))));
    assert!(!revival_proof_holds(Some(Err::<(), ()>(()))));
    assert!(revival_proof_holds(None::<Result<(), ()>>));

    let waiting = Waiting::new().await;
    let at = layer2_core::now_rfc3339();
    let next = revived(&waiting.snapshot.lineage.sandbox, &at, "member");
    let transaction = |proof| SandboxTransaction::SaveSandboxAndAppend {
        command_revival: proof,
        released_runtime: None,
        expected_revision: next.revision - 1,
        sandbox: Box::new(next.clone()),
        event_at: at.clone(),
        event: REVIVED,
    };
    let proven = transaction(Some(waiting.proof.clone()));
    require_current_revival(&proven).unwrap();
    tokio::time::advance(MAX_MEMBERSHIP_AGE).await;
    assert!(matches!(
        require_current_revival(&proven),
        Err(SandboxStoreError::Conflict)
    ));
    require_current_revival(&transaction(None)).unwrap();
}

#[test]
fn a_tombstone_keeps_its_three_fields() {
    let stored = DirTombstone {
        home_identity: "home".into(),
        incarnation_id: "incarnation".into(),
        path: "/home/cma/removed".into(),
    };
    let requested = requested_tombstones(vec![stored.clone()]);
    let [entry] = requested.as_slice() else {
        panic!("one directory was stored");
    };
    assert_eq!(entry.home_identity, "home");
    assert_eq!(entry.incarnation_id, "incarnation");
    assert_eq!(entry.path, "/home/cma/removed");
    assert_eq!(acknowledged_tombstones(&requested), [stored]);
}

#[test]
fn errors_of_other_owners_keep_their_kind() {
    let driver = || mongodb::error::Error::custom("driver");
    for error in [
        WorkspaceError::Driver(driver()),
        WorkspaceError::Retry(driver()),
    ] {
        assert!(matches!(tombstone_error(error), ApplyError::Driver(_)));
    }
    let refused = tombstone_error(WorkspaceError::Domain(SandboxStoreError::NotFound));
    assert!(matches!(
        refused,
        ApplyError::Domain(SandboxStoreError::NotFound)
    ));
    let lost = command_error(agent_commands::ApplyError::Driver(driver()), ledger_error);
    assert!(matches!(lost, ApplyError::Driver(_)));
    let refused = agent_commands::ApplyError::Domain(CommandLedgerError::Corrupt);
    assert!(matches!(
        command_error(refused, ledger_error),
        ApplyError::Domain(SandboxStoreError::Corrupt(_))
    ));
}

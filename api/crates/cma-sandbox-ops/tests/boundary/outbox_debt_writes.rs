//! Debt writes through the caller's MongoDB transaction.

use bson::{doc, Bson, Document};
use cma_core_store::outbox_debt_state::GuardResolution;
use cma_core_store::outbox_debt_storage::WriterError;
use cma_core_store::outbox_debt_transaction::{new_debt_row, DebtSession, OriginRows};
use cma_sandbox_ops::outbox_records::{
    debt_transaction::{validate_guard_row, DebtChecks, DebtTransaction},
    fields::encode,
    identity::{DebtOriginExt as _, DebtOriginStorageExt as _, GuardStorageExt as _},
    pending_authorization::HomeDispatchMarks,
    stored_identity::RowChecks,
    PendingIntent,
};
use cma_sandbox_ops::outbox_shared_values::{
    CredentialTarget, DebtResource, GuardOutcome, GuardRef, InsertOutcome, Origin,
    PreparedMintIdentity,
};
use cma_types::{CompensationDebtKind, OutboxStatus, WorkspaceId};
use mongodb::{ClientSession, Collection};

use super::outbox_record_storage::{origin, own};
use super::scripted_server::{accepted, found, matched, server, Commands};
use CompensationDebtKind::CredentialRevoke;

pub(super) fn create() -> Origin {
    origin(own(), "create", 3)
}

pub(super) fn parent(origin: &Origin, status: &str, kind: &str, phase: &str) -> Document {
    doc! {
        "_id": "sandbox", "owner": origin.owner_id.as_str(), "status": status,
        "op_lease": {"op_id": &origin.op_id, "op_fence": origin.write_fence as i64,
            "admitted_fence": origin.op_fence as i64, "op_kind": kind, "phase": phase},
    }
}

pub(super) fn guard() -> GuardRef {
    let origin = create();
    GuardRef {
        debt_key: origin.debt_key(CredentialRevoke),
        mint_key: origin.key_tree().credential_issuance_key(),
        origin,
    }
}

pub(super) fn request() -> PreparedMintIdentity {
    PreparedMintIdentity {
        provider_identity: "a".repeat(64),
        request_digest: "b".repeat(64),
    }
}

pub(super) fn guard_row(
    guard: &GuardRef,
    status: OutboxStatus,
    dispatched: bool,
    resolution: Option<GuardResolution>,
) -> Document {
    let mut row = new_debt_row(guard.envelope().unwrap(), None, status, 1);
    if dispatched {
        row.insert("prepared", encode(&request()).unwrap());
    }
    if let Some(resolution) = resolution {
        row.insert("guard_resolution", encode(&resolution).unwrap());
    }
    row
}

pub(super) fn key_intent() -> PendingIntent {
    PendingIntent::CredentialRevoke(vec![CredentialTarget::Key {
        provider_identity: "a".repeat(64),
        provider_key_id: "key".into(),
    }])
}

pub(super) fn payable(origin: &Origin, intent: &PendingIntent, status: OutboxStatus) -> Document {
    let (kind, payload) = intent.immutable_payload(origin).unwrap();
    let mut envelope = origin.envelope(kind).unwrap();
    envelope.insert("payload", payload);
    envelope.insert("source_guard", Bson::Null);
    new_debt_row(envelope, None, status, 1)
}

pub(super) struct Fixture {
    debts: Collection<Document>,
    sandboxes: Collection<Document>,
    workspaces: Collection<Document>,
    agents: Collection<Document>,
    session: ClientSession,
    commands: Commands,
}

impl Fixture {
    pub(super) async fn open(rows: Vec<Document>) -> Self {
        let (client, commands) = server(move |name, command| match name {
            "find" => {
                let filter = command.get_document("filter").unwrap();
                let id = filter.get_str("_id").unwrap();
                found(
                    rows.iter()
                        .filter(|row| row.get_str("_id").ok() == Some(id))
                        .cloned(),
                )
            }
            "insert" => doc! {"ok": 1, "n": command.get_array("documents").unwrap().len() as i32},
            "update" => matched(1),
            _ => accepted(),
        })
        .await;
        let db = client.database("fixture");
        let mut session = client.start_session().await.unwrap();
        session.start_transaction().await.unwrap();
        Self {
            debts: db.collection("outbox_debts"),
            sandboxes: db.collection("sandboxes"),
            workspaces: db.collection("workspaces"),
            agents: db.collection("agents"),
            session,
            commands,
        }
    }

    pub(super) fn debts(&mut self) -> DebtTransaction<'_> {
        DebtTransaction {
            debts: DebtSession::new(&self.debts, &mut self.session),
            origins: OriginRows {
                sandboxes: &self.sandboxes,
                workspaces: &self.workspaces,
                agents: &self.agents,
            },
            checks: DebtChecks {
                rows: RowChecks {
                    supplemental_key: |_| Ok(None),
                    mint_name: |_| true,
                },
                home: HomeDispatchMarks {
                    dispatch: "dispatch",
                    single_origin: "single_origin",
                    single_send: |marker| marker,
                },
            },
        }
    }

    pub(super) fn sent(&self, expected: &[&str]) -> Vec<Document> {
        let sent = self.commands.lock().unwrap();
        let names: Vec<_> = sent
            .iter()
            .map(|command| command.keys().next().unwrap())
            .collect();
        assert_eq!(names, expected);
        for (position, command) in sent.iter().enumerate() {
            assert!(command.contains_key("lsid"));
            assert_eq!(command.get("lsid"), sent[0].get("lsid"));
            assert_eq!(command.get("txnNumber"), sent[0].get("txnNumber"));
            assert!(!command.get_bool("autocommit").unwrap());
            assert_eq!(command.contains_key("startTransaction"), position == 0);
        }
        sent.clone()
    }
}

pub(super) fn insert_rows(command: &Document) -> &Vec<Bson> {
    command.get_array("documents").unwrap()
}

pub(super) fn update(command: &Document) -> &Document {
    command.get_array("updates").unwrap()[0]
        .as_document()
        .unwrap()
}

#[tokio::test]
async fn a_child_debt_also_reads_its_open_sandbox() {
    let child = origin(
        DebtResource::Workspace(WorkspaceId("child".into())),
        "remove",
        3,
    );
    let mut workspace = parent(&child, "removing", "remove_workspace", "executing");
    workspace.insert("_id", "child");
    workspace.insert("sandbox_id", "sandbox");
    let sandbox = doc! {"_id": "sandbox", "owner": "owner", "status": "active"};

    let mut fixture = Fixture::open(vec![workspace.clone(), sandbox]).await;
    assert_eq!(fixture.debts().origin_row(&child).await.unwrap(), workspace);
    let commands = fixture.sent(&["find", "find"]);
    assert_eq!(commands[0].get_str("find").unwrap(), "workspaces");
    assert_eq!(commands[1].get_str("find").unwrap(), "sandboxes");
    assert_eq!(
        commands[1].get_document("filter").unwrap(),
        &doc! {"_id": "sandbox", "owner": "owner", "status": {"$nin": ["retiring", "retired"]}},
    );
    let mut fixture = Fixture::open(vec![workspace.clone()]).await;
    assert!(matches!(
        fixture.debts().origin_row(&child).await,
        Err(WriterError::Superseded)
    ));
    fixture.sent(&["find", "find"]);
    workspace.insert("sandbox_id", "foreign");
    let mut fixture = Fixture::open(vec![workspace]).await;
    assert!(matches!(
        fixture.debts().origin_row(&child).await,
        Err(WriterError::Invalid(_))
    ));
    fixture.sent(&["find"]);
}

#[tokio::test]
async fn a_debt_is_inserted_once() {
    let origin = origin(own(), "retire", 4);
    let intent = key_intent();
    let row = payable(&origin, &intent, OutboxStatus::Pending);
    let mut fixture = Fixture::open(vec![]).await;
    let first = fixture
        .debts()
        .put_pending(&origin, &intent, None, 1, None)
        .await;
    assert_eq!(first.unwrap(), InsertOutcome::Inserted);
    assert_eq!(
        insert_rows(&fixture.sent(&["find", "insert"])[1]),
        &[Bson::Document(row.clone())]
    );

    let mut fixture = Fixture::open(vec![row]).await;
    let repeated = fixture
        .debts()
        .put_pending(&origin, &intent, None, 2, None)
        .await;
    assert_eq!(
        repeated.unwrap(),
        InsertOutcome::Existing(OutboxStatus::Pending)
    );
    fixture.sent(&["find"]);
    let changed_source = fixture
        .debts()
        .put_pending(&origin, &intent, Some("other"), 2, None)
        .await;
    assert!(matches!(
        changed_source,
        Err(WriterError::DuplicateConflict)
    ));
    fixture.sent(&["find", "find"]);
}

#[tokio::test]
async fn a_payable_debt_never_replaces_an_open_guard() {
    let origin = create();
    let intent = key_intent();
    for row in [
        guard_row(&guard(), OutboxStatus::GuardPending, false, None),
        payable(&origin, &intent, OutboxStatus::GuardPending),
    ] {
        let mut fixture = Fixture::open(vec![row]).await;
        let answer = fixture
            .debts()
            .put_pending(&origin, &intent, None, 1, None)
            .await;
        assert!(matches!(answer, Err(WriterError::DuplicateConflict)));
        fixture.sent(&["find"]);
    }
}

#[tokio::test]
async fn a_guard_needs_the_executing_create() {
    let guard = guard();
    for (phase, allowed) in [("executing", true), ("fencing_rollback", false)] {
        let row = parent(&guard.origin, "provisioning", "provision_sandbox", phase);
        let mut fixture = Fixture::open(vec![row]).await;
        let answer = fixture
            .debts()
            .put_guard(&guard.origin, &guard.mint_key, 1)
            .await;
        if allowed {
            assert_eq!(answer.unwrap().debt_key, guard.debt_key);
            let commands = fixture.sent(&["find", "find", "insert"]);
            let expected = guard_row(&guard, OutboxStatus::GuardPending, false, None);
            assert_eq!(insert_rows(&commands[2]), &[Bson::Document(expected)]);
        } else {
            assert!(matches!(answer, Err(WriterError::Superseded)));
            fixture.sent(&["find"]);
        }
    }
}

#[tokio::test]
async fn a_guard_is_resolved_once() {
    let guard = guard();
    let parent = parent(&guard.origin, "active", "provision_sandbox", "executing");
    let resolution = GuardResolution::GuardClearedOnSuccess;
    let row = guard_row(&guard, OutboxStatus::GuardPending, true, None);
    let mut fixture = Fixture::open(vec![parent.clone(), row]).await;
    let result = fixture.debts().settle_guard(&guard, &request()).await;
    assert_eq!(
        result.unwrap(),
        GuardOutcome::Applied(OutboxStatus::Settled)
    );
    let commands = fixture.sent(&["find", "find", "update"]);
    let update = update(&commands[2]);
    let filter = update.get_document("q").unwrap();
    assert_eq!(filter.get_str("status").unwrap(), "guard_pending");
    assert_eq!(
        filter.get_document("prepared").unwrap(),
        &encode(&request()).unwrap()
    );
    assert_eq!(
        filter.get_document("guard_resolution").unwrap(),
        &doc! {"$exists": false}
    );
    assert_eq!(
        update.get_document("u").unwrap(),
        &doc! {"$set": {"status": "settled", "guard_resolution": encode(&resolution).unwrap()}},
    );

    let row = guard_row(&guard, OutboxStatus::Settled, true, Some(resolution));
    let mut fixture = Fixture::open(vec![parent, row]).await;
    let result = fixture.debts().settle_guard(&guard, &request()).await;
    assert_eq!(
        result.unwrap(),
        GuardOutcome::Existing(OutboxStatus::Settled)
    );
    fixture.sent(&["find", "find"]);
}

#[tokio::test]
async fn only_the_recorded_mint_clears_its_guard() {
    let guard = guard();
    let parent = parent(&guard.origin, "active", "provision_sandbox", "executing");
    let wrong = PreparedMintIdentity {
        request_digest: "c".repeat(64),
        ..request()
    };
    for (recorded, completed) in [(true, wrong), (false, request())] {
        let row = guard_row(&guard, OutboxStatus::GuardPending, recorded, None);
        let mut fixture = Fixture::open(vec![parent.clone(), row]).await;
        let result = fixture.debts().settle_guard(&guard, &completed).await;
        assert!(matches!(result, Err(WriterError::Superseded)));
        fixture.sent(&["find", "find"]);
    }
}

#[tokio::test]
async fn a_rollback_starts_only_a_dispatched_guard() {
    let guard = guard();
    let mut parent = parent(
        &guard.origin,
        "failed",
        "provision_sandbox",
        "fencing_rollback",
    );
    let open = guard_row(&guard, OutboxStatus::GuardPending, true, None);
    let mut locked = Fixture::open(vec![parent.clone(), open]).await;
    assert!(matches!(
        locked.debts().activate_guard(&guard, 47).await,
        Err(WriterError::Superseded)
    ));
    locked.sent(&["find"]);
    parent.insert("owner_slot_released", true);
    for (dispatched, expected, resolution) in [
        (
            true,
            OutboxStatus::Pending,
            GuardResolution::RollbackActivated,
        ),
        (
            false,
            OutboxStatus::Settled,
            GuardResolution::DispatchNeverReserved { retirement: None },
        ),
    ] {
        let row = guard_row(&guard, OutboxStatus::GuardPending, dispatched, None);
        let mut fixture = Fixture::open(vec![parent.clone(), row]).await;
        assert_eq!(
            fixture.debts().activate_guard(&guard, 47).await.unwrap(),
            GuardOutcome::Applied(expected),
        );
        let commands = fixture.sent(&["find", "find", "update"]);
        let set = update(&commands[2])
            .get_document("u")
            .unwrap()
            .get_document("$set")
            .unwrap();
        assert_eq!(
            set.get_document("guard_resolution").unwrap(),
            &encode(&resolution).unwrap()
        );
        assert_eq!(
            set.get_i64("next_attempt_at_ms").ok(),
            dispatched.then_some(47)
        );
    }
}

#[test]
fn a_guard_row_keeps_its_own_identity() {
    let guard = guard();
    let row = guard_row(&guard, OutboxStatus::GuardPending, false, None);
    validate_guard_row(&guard, &row).unwrap();
    for (field, value) in [("_id", "other"), ("op_id", "other"), ("owner_id", "other")] {
        let mut changed = row.clone();
        changed.insert(field, value);
        assert!(matches!(
            validate_guard_row(&guard, &changed),
            Err(WriterError::DuplicateConflict)
        ));
    }
    let mut changed = row;
    changed.insert("status", "pending");
    assert!(matches!(
        validate_guard_row(&guard, &changed),
        Err(WriterError::Invalid(_))
    ));
}

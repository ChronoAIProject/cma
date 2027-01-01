//! The attached runtime of an Agent, read in one snapshot between two checks of its owner.
use super::{
    command_row_authority::command,
    mongo_peer::{found, Peer},
    runtime_attachment::{startup, startup_of, Startup},
    startup_open_codec::recovered_claim,
};
use cma_core_store::{
    agent_commands::records,
    agent_runtime_attachment::{
        decode, invalid,
        rules::{owner_current, sandbox_attached},
        witness::{
            read_runtime_attachment, AttachmentRead, OwnerCheck, ProvedStartup, RetainedChoice,
            RuntimeAttachmentWitness,
        },
        FIELD,
    },
    conversation_checkpoint_storage::FIELD as CHECKPOINT,
    workspaces::workspace_document,
    worktrees::worktree_document,
    CoreStore,
};
use cma_kit_mongo::record_bson;
use layer2_core::{
    agent_ownership::{OwnershipError, OwnershipToken},
    sandbox::{
        agent_io::{AdmittedAgentCommand, AgentResponseStatus},
        store::{AgentMessageCheckpoint, AgentStartupClaim, SandboxStoreError},
        Agent, AgentStatus, AgentStopReason, AgentUpdateOutcome, Sandbox, SandboxStatus, Workspace,
        WorkspaceStatus, Worktree, WorktreeStatus,
    },
    DeterministicKeyTree,
};
use mongodb::bson::{deserialize_from_bson, doc, Bson, Document, Timestamp};
use serde::de::DeserializeOwned;
use std::sync::{Arc, Mutex};

const TIME: Timestamp = Timestamp {
    time: 70,
    increment: 3,
};
const PINNED: &str = "2048fdcc-f81d-401f-8f45-8c5f9c468770";
const LATER: &str = "93111111-1111-4111-8111-111111111112";
/// The stored choice that the application reads from the same row.
const CHOICE: &str = "choice";
/// A finished read: the owner, the Agent, its three parents and the owner again.
const WHOLE: [&str; 6] = [
    "owner",
    "agents",
    "sandboxes",
    "workspaces",
    "worktrees",
    "owner",
];

type Steps = Arc<Mutex<Vec<String>>>;

/// The application of these tests: it answers each owner check in turn.
struct Source {
    core: CoreStore,
    checks: Mutex<Vec<OwnerCheck>>,
    steps: Steps,
    owner: OwnershipToken,
}

fn record<T: DeserializeOwned>(row: &Document) -> Result<T, SandboxStoreError> {
    deserialize_from_bson(row.get("record").cloned().unwrap_or(Bson::Null))
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

impl Source {
    async fn read(
        &self,
        owner: &OwnershipToken,
        startup: Option<ProvedStartup<'_>>,
    ) -> Result<Option<RuntimeAttachmentWitness>, SandboxStoreError> {
        let source = AttachmentRead {
            store: self,
            core: &self.core,
            read_agent: record,
            read_sandbox: record,
            reopens: |sandbox, operation, fence| {
                sandbox.name == "reopened" && operation == "b".repeat(64) && fence == 9
            },
            check_owner: |source, owner| {
                Box::pin(async move {
                    assert_eq!(owner, &source.owner);
                    source.steps.lock().unwrap().push("owner".into());
                    source.checks.lock().unwrap().remove(0)
                })
            },
            read_choice: |row, agent| RetainedChoice {
                application_revision: Some(agent.revision),
                observation: row.get(CHOICE).cloned(),
            },
        };
        read_runtime_attachment(&source, owner, startup).await
    }
}

/// The stored rows of an Agent whose startup finished.
struct Rows {
    startup: Startup,
    agent: Agent,
    sandbox: Sandbox,
    workspace: Workspace,
    worktree: Worktree,
    /// Fields that the row of the Agent gets last. A field without a value is removed.
    fields: Vec<Damage>,
    /// Fields that the row of the first command gets last.
    command: Vec<Damage>,
    missing: &'static str,
    checks: Vec<OwnerCheck>,
}

fn rows() -> Rows {
    rows_of(startup())
}

fn rows_of(startup: Startup) -> Rows {
    let mut agent = startup.claim.agent.clone();
    agent.conversation.conversation_id = Some("conversation-fixture".into());
    agent.conversation.runtime_generation = Some(8);
    agent.conversation.last_seq = 7;
    let mut sandbox = startup.claim.sandbox.clone();
    sandbox.status = SandboxStatus::Active;
    let workspace = startup.claim.workspace.clone();
    let mut worktree = startup.claim.worktree.clone();
    worktree.status = WorktreeStatus::Ready;
    Rows {
        startup,
        agent,
        sandbox,
        workspace,
        worktree,
        fields: vec![],
        command: vec![],
        missing: "",
        checks: vec![Some(Ok(())), Some(Ok(()))],
    }
}

/// The first command as its startup leaves it: queued under the operation and the fence of the claim.
fn released_command(claim: &AgentStartupClaim) -> Document {
    let mut row = records::document(&command()).unwrap();
    let lease = &claim.lease;
    let key = lease
        .effect_keys("agt_fixture")
        .supervisor_operation_key("open_agent_complete");
    row.insert("_id", "command-1");
    row.insert("agent_id", "agt_fixture");
    row.insert(
        "startup_operation",
        doc! {"op_id": &lease.op_id, "admission_key": key.as_str()},
    );
    let fence = i64::try_from(lease.op_fence).unwrap();
    row.insert("startup_release_fence", fence);
    row
}

fn with_command() -> Rows {
    admitted(rows())
}

/// Let the startup of these rows admit a first command.
fn admitted(mut rows: Rows) -> Rows {
    let receipt = command().receipt;
    let ready = rows.startup.row.get_document_mut("startup_ready_receipt");
    let stored = record_bson(&receipt).unwrap();
    ready.unwrap().insert("first_command", stored);
    rows.startup.claim.first_command = Some(receipt);
    rows
}

/// A change of one stored field. A field without a value is removed.
type Damage = (&'static str, Option<Bson>);

fn set_last(row: &mut Document, fields: &[Damage]) {
    for (name, value) in fields {
        match value {
            Some(value) => row.insert(*name, value.clone()),
            None => row.remove(name),
        };
    }
}

/// Every way in which the stored first command does not prove its release.
fn unproved_releases(row: &Document) -> Vec<Damage> {
    let fence = row.get_i64("startup_release_fence").unwrap();
    let operation = row.get_document("startup_operation").unwrap();
    let changed = |field: &str, value: Bson| {
        let mut operation = operation.clone();
        operation.insert(field, value);
        Some(Bson::from(operation))
    };
    let mut record = row.get_document("record").unwrap().clone();
    let receipt = record.get_document_mut("receipt").unwrap();
    receipt.insert("agent_order", 8_i64);
    vec![
        ("status", Some(Bson::Null)),
        ("status", Some("unknown".into())),
        ("status", Some(1_i32.into())),
        ("status", None),
        ("status", Some("pending_startup".into())),
        ("startup_release_fence", Some((fence + 1).into())),
        ("startup_release_fence", Some(Bson::Null)),
        ("startup_release_fence", None),
        ("startup_operation", changed("op_id", "other".into())),
        (
            "startup_operation",
            changed("admission_key", "other".into()),
        ),
        ("startup_operation", changed("extra", true.into())),
        ("startup_operation", None),
        ("record", Some(record.into())),
    ]
}

/// What one read gave, its steps in order and its MongoDB commands.
struct Read {
    witness: Result<Option<RuntimeAttachmentWitness>, SandboxStoreError>,
    steps: Vec<String>,
    commands: Vec<Document>,
}

impl Rows {
    fn stored(&self) -> Vec<(&'static str, Document)> {
        let mut agent = self.startup.row.clone();
        agent.insert("_id", self.agent.id.as_str());
        agent.insert("record", record_bson(&self.agent).unwrap());
        agent.insert(FIELD, self.startup.attachment.clone());
        set_last(&mut agent, &self.fields);
        let mut first = released_command(&self.startup.claim);
        set_last(&mut first, &self.command);
        let sandbox = doc! {
            "_id": self.sandbox.id.as_str(), "owner": self.sandbox.owner.as_str(),
            "record": record_bson(&self.sandbox).unwrap(),
        };
        let mut rows = vec![
            ("agents", agent),
            ("sandboxes", sandbox),
            ("workspaces", workspace_document(&self.workspace).unwrap()),
            ("worktrees", worktree_document(&self.worktree).unwrap()),
            ("agent_commands", first),
        ];
        rows.retain(|(name, _)| *name != self.missing);
        rows
    }

    fn source(&self, core: CoreStore, steps: &Steps) -> Source {
        Source {
            core,
            checks: Mutex::new(self.checks.clone()),
            steps: Arc::clone(steps),
            owner: self.startup.owner.clone(),
        }
    }

    async fn read(self, with_startup: bool) -> Read {
        let stored = self.stored();
        let steps = Steps::default();
        let seen = Arc::clone(&steps);
        let peer = Peer::start(move |command| {
            let Ok(name) = command.get_str("find") else {
                return None;
            };
            seen.lock().unwrap().push(name.into());
            let row = stored.iter().find(|(collection, _)| *collection == name);
            let row = row.map(|(_, row)| row.clone());
            let mut answer = found(command, row.into_iter().collect()).unwrap();
            let cursor = answer.get_document_mut("cursor").unwrap();
            cursor.insert("atClusterTime", TIME);
            Some(answer)
        })
        .await;
        let source = self.source(peer.store(), &steps);
        let startup = with_startup.then_some((&self.startup.claim, &self.startup.proof));
        let witness = source.read(&self.startup.owner, startup).await;
        let steps = steps.lock().unwrap().clone();
        Read {
            witness,
            steps,
            commands: peer.sent(),
        }
    }

    /// Read rows that must give no witness, and name the last collection that was read.
    async fn refused_after(self, with_startup: bool, case: &str) -> String {
        let read = self.read(with_startup).await;
        assert!(matches!(read.witness, Ok(None)), "{case}");
        let owner = read.steps.iter().filter(|step| *step == "owner").count();
        assert_eq!(owner, 1, "{case} asks for its owner only once");
        read.steps.last().unwrap().clone()
    }
}

impl Read {
    fn stream(&self) -> Option<String> {
        let witness = self.witness.as_ref().unwrap().as_ref().unwrap();
        witness
            .attachment
            .stream_id
            .map(|stream| stream.to_string())
    }

    fn error(self) -> SandboxStoreError {
        self.witness.err().expect("the read fails")
    }
}

#[tokio::test]
async fn only_a_current_owner_gets_a_witness() {
    // Without an ownership store and for a stale owner nothing is read.
    for first in [None, Some(Err(OwnershipError::Stale))] {
        let read = Rows {
            checks: vec![first],
            ..rows()
        };
        let read = read.read(false).await;
        assert!(matches!(read.witness, Ok(None)));
        assert_eq!(read.steps, ["owner"]);
        assert!(read.commands.is_empty());
    }
    let failures = [
        OwnershipError::IncompatibleProtocol,
        OwnershipError::Invalid("the row".into()),
        OwnershipError::Unavailable("the store".into()),
    ];
    for failure in failures {
        let expected = SandboxStoreError::Unavailable(failure.to_string());
        let first = Rows {
            checks: vec![Some(Err(failure.clone()))],
            ..rows()
        };
        let first = first.read(false).await;
        assert_eq!(first.steps, ["owner"]);
        assert_eq!(first.error(), expected);
        let second = Rows {
            checks: vec![Some(Ok(())), Some(Err(failure.clone()))],
            ..rows()
        };
        let second = second.read(false).await;
        assert_eq!(second.steps, WHOLE);
        assert_eq!(second.error(), expected);
        assert_eq!(owner_current(Some(Err(failure.clone()))), Err(failure));
    }
    // An owner that was lost during the snapshot gets nothing of it.
    let lost = Rows {
        checks: vec![Some(Ok(())), Some(Err(OwnershipError::Stale))],
        ..rows()
    };
    let lost = lost.read(false).await;
    assert!(matches!(lost.witness, Ok(None)));
    assert_eq!(lost.steps, WHOLE);
    assert_eq!(owner_current(None), Ok(false));
    assert_eq!(owner_current(Some(Err(OwnershipError::Stale))), Ok(false));
    assert_eq!(owner_current(Some(Ok(()))), Ok(true));
}

#[tokio::test]
async fn the_rows_are_read_on_one_session() {
    let mut expected = rows();
    // Each parent has its own name, so a swapped row cannot pass.
    expected.sandbox.name = "the sandbox".into();
    expected.worktree.name = "the worktree".into();
    expected.fields = vec![(CHOICE, Some("kept".into()))];
    let (agent, sandbox) = (expected.agent.clone(), expected.sandbox.clone());
    let (worktree, attached) = (
        expected.worktree.clone(),
        decode(&expected.startup.attachment).unwrap(),
    );
    let read = expected.read(true).await;
    assert_eq!(read.steps, WHOLE);
    let filters: Vec<_> = read
        .commands
        .iter()
        .map(|command| command.get_document("filter").unwrap().clone())
        .collect();
    assert_eq!(
        filters,
        [
            doc! {"_id": "agt_fixture"},
            doc! {"_id": "sbx_lifecycle", "owner": "owner"},
            doc! {"_id": "wks_fixture", "owner": "owner"},
            doc! {"_id": "wkt_fixture", "owner": "owner"},
        ]
    );
    let session = read.commands[0].get_document("lsid").unwrap();
    for (at, command) in read.commands.iter().enumerate() {
        assert_eq!(command.get_document("lsid").unwrap(), session);
        let concern = command.get_document("readConcern").unwrap();
        // The collections keep their majority concern beside the time of the session.
        assert_eq!(concern.get_str("level").unwrap(), "majority");
        let time = (at > 0).then_some(TIME);
        assert_eq!(concern.get_timestamp("atClusterTime").ok(), time);
    }
    let witness = read.witness.unwrap().unwrap();
    assert!(witness.agent == agent);
    assert!(witness.sandbox == sandbox);
    assert!(witness.worktree == worktree);
    assert!(witness.attachment == attached);
    // The application reads its choice from the same Agent row.
    assert_eq!(witness.choice.observation, Some("kept".into()));
    let revision = witness.choice.application_revision;
    assert_eq!(revision, Some(agent.revision));

    let peer = Peer::start(|command| {
        let failed = doc! {"ok": 0, "code": 2, "codeName": "BadValue", "errmsg": "no answer"};
        command.contains_key("find").then_some(failed)
    })
    .await;
    let rows = rows();
    let source = Source {
        core: peer.store(),
        checks: Mutex::new(rows.checks),
        steps: Steps::default(),
        owner: rows.startup.owner.clone(),
    };
    let failed = source.read(&rows.startup.owner, None).await;
    assert!(
        matches!(failed, Err(SandboxStoreError::Unavailable(text)) if text.contains("no answer"))
    );
}

#[tokio::test]
async fn an_agent_without_its_conversation_has_no_attachment() {
    let changes: [(&str, fn(&mut Rows)); 9] = [
        ("no Agent", |rows| rows.missing = "agents"),
        ("a paused Agent", |rows| {
            rows.agent.status = AgentStatus::Paused
        }),
        ("an Agent that must stop", |rows| {
            rows.agent.requested_stop_reason = Some(AgentStopReason::Owner)
        }),
        ("a deleted Agent", |rows| {
            rows.agent.deleted_at = Some("2026-09-05T00:00:00Z".into())
        }),
        ("another Agent", |rows| rows.agent.id.0 = "agt_other".into()),
        ("no attachment", |rows| rows.fields = vec![(FIELD, None)]),
        ("another conversation", |rows| {
            rows.agent.conversation.conversation_id = Some("other".into())
        }),
        ("no conversation", |rows| {
            rows.agent.conversation.conversation_id = None
        }),
        ("another generation", |rows| {
            rows.agent.conversation.runtime_generation = Some(9)
        }),
    ];
    for (case, change) in changes {
        let mut changed = rows();
        change(&mut changed);
        assert_eq!(changed.refused_after(false, case).await, "agents", "{case}");
    }
    let mut incomplete = rows().startup.attachment;
    incomplete.remove("boot_id");
    for value in [Bson::Null, Bson::Int64(1), Bson::Document(incomplete)] {
        let mut corrupt = rows();
        corrupt.fields = vec![(FIELD, Some(value))];
        assert_eq!(corrupt.read(false).await.error(), invalid());
    }
}

#[tokio::test]
async fn every_parent_must_agree() {
    let missing: [(&str, fn(&mut Rows)); 9] = [
        ("sandboxes", |rows| rows.missing = "sandboxes"),
        ("sandboxes", |rows| rows.sandbox.runtime = None),
        ("sandboxes", |rows| {
            rows.sandbox.runtime.as_mut().unwrap().runtime_id = "other".into()
        }),
        ("workspaces", |rows| rows.missing = "workspaces"),
        ("workspaces", |rows| {
            rows.workspace.sandbox_id.0 = "sbx_other".into()
        }),
        ("worktrees", |rows| rows.missing = "worktrees"),
        ("worktrees", |rows| {
            rows.worktree.sandbox_id.0 = "sbx_other".into()
        }),
        ("worktrees", |rows| {
            rows.worktree.workspace_id.0 = "wks_other".into()
        }),
        ("worktrees", |rows| rows.worktree.agent_id = None),
    ];
    for (at, (last, change)) in missing.into_iter().enumerate() {
        let mut changed = rows();
        change(&mut changed);
        let case = format!("change {at}");
        assert_eq!(changed.refused_after(false, &case).await, last, "{case}");
    }
    let mut taken = rows();
    taken.worktree.agent_id.as_mut().unwrap().0 = "agt_other".into();
    let last = taken.refused_after(false, "the tree of another Agent");
    assert_eq!(last.await, "worktrees");
    for status in [
        SandboxStatus::Provisioning,
        SandboxStatus::Pausing,
        SandboxStatus::Paused,
        SandboxStatus::Reviving,
        SandboxStatus::Rotating,
        SandboxStatus::Retiring,
        SandboxStatus::Failed,
        SandboxStatus::Retired,
    ] {
        let mut idle = rows();
        idle.sandbox.status = status;
        let case = format!("{status:?}");
        assert_eq!(idle.refused_after(false, &case).await, "sandboxes");
    }
    for status in [
        WorkspaceStatus::Preparing,
        WorkspaceStatus::Removing,
        WorkspaceStatus::Failed,
        WorkspaceStatus::Removed,
    ] {
        let mut unready = rows();
        unready.workspace.status = status;
        let case = format!("{status:?}");
        assert_eq!(unready.refused_after(false, &case).await, "workspaces");
    }
    for status in [
        WorktreeStatus::Creating,
        WorktreeStatus::Failed,
        WorktreeStatus::Removing,
        WorktreeStatus::Removed,
    ] {
        let mut unready = rows();
        unready.worktree.status = status;
        let case = format!("{status:?}");
        assert_eq!(unready.refused_after(false, &case).await, "worktrees");
    }
    assert!(sandbox_attached(true, true));
    assert!(!sandbox_attached(false, true) && !sandbox_attached(true, false));
}

#[tokio::test]
async fn a_first_command_must_be_released_by_its_startup() {
    let read = with_command().read(true).await;
    assert!(matches!(read.witness, Ok(Some(_))));
    let steps = [
        "owner",
        "agents",
        "agent_commands",
        "sandboxes",
        "workspaces",
        "worktrees",
        "owner",
    ];
    assert_eq!(read.steps, steps);
    let find = &read.commands[1];
    assert_eq!(
        find.get_document("filter").unwrap(),
        &doc! {"_id": "command-1", "agent_id": "agt_fixture"}
    );
    // The rule judges the whole row, so no field is left out.
    assert!(!find.contains_key("projection"));
    let concern = find.get_document("readConcern").unwrap();
    assert_eq!(concern.get_timestamp("atClusterTime").ok(), Some(TIME));

    let held = Rows {
        missing: "agent_commands",
        ..with_command()
    };
    let last = held.refused_after(true, "a command that still waits");
    assert_eq!(last.await, "agent_commands");
    // Only a startup asks for the command.
    let later = Rows {
        missing: "agent_commands",
        ..with_command()
    };
    assert_eq!(later.read(false).await.steps, WHOLE);
}

#[tokio::test]
async fn a_first_command_needs_a_positive_release() {
    let own = released_command(&with_command().startup.claim);
    for (field, value) in unproved_releases(&own) {
        let case = format!("{field} {value:?}");
        let damaged = Rows {
            command: vec![(field, value)],
            ..with_command()
        };
        let last = damaged.refused_after(true, &case).await;
        assert_eq!(last, "agent_commands", "{case}");
    }
    // Every state after the start is a release, also one that has already ended.
    for status in [
        AgentResponseStatus::Queued,
        AgentResponseStatus::InProgress,
        AgentResponseStatus::WaitingAction,
        AgentResponseStatus::Completed,
        AgentResponseStatus::Cancelled,
    ] {
        let mut row = own.clone();
        let later = AdmittedAgentCommand {
            status,
            ..command()
        };
        row.extend(records::document(&later).unwrap());
        let fields = ["status", "record"].map(|field| (field, row.get(field).cloned()));
        let later = Rows {
            command: fields.into(),
            ..with_command()
        };
        let read = later.read(true).await;
        assert!(matches!(read.witness, Ok(Some(_))), "{status:?}");
    }
    // A startup without a first command asks for none.
    let none = Rows {
        missing: "agent_commands",
        ..rows()
    };
    let read = none.read(true).await;
    assert!(matches!(read.witness, Ok(Some(_))));
    assert_eq!(read.steps, WHOLE);
}

/// A startup on a replaced Worktree. Its first command still names the start that admitted it.
fn recovered(command: Vec<Damage>) -> Rows {
    let keys = DeterministicKeyTree::new("agt_fixture", "start-original", 3);
    let key = keys.supervisor_operation_key("open_agent_complete");
    let original = doc! {"op_id": "start-original", "admission_key": key.as_str()};
    let mut rows = admitted(rows_of(startup_of(recovered_claim())));
    let origin = doc! {"op_id": "start-original", "originating_fence": 3_i64};
    rows.fields = vec![("startup_command_origin", Some(origin.into()))];
    rows.command = vec![("startup_operation", Some(original.into()))];
    rows.command.extend(command);
    rows
}

/// The operation of the recovery itself, which has admitted no command.
fn recovery_operation() -> Damage {
    let own = released_command(&recovered_claim());
    ("startup_operation", own.get("startup_operation").cloned())
}

#[tokio::test]
async fn a_recovered_startup_keeps_the_operation_of_its_first_command() {
    let read = recovered(vec![]).read(true).await;
    assert!(matches!(read.witness, Ok(Some(_))));
    for damage in [
        recovery_operation(),
        ("status", Some("pending_startup".into())),
        ("status", Some(Bson::Null)),
        ("startup_release_fence", Some(3_i64.into())),
    ] {
        let case = format!("{damage:?}");
        let last = recovered(vec![damage]).refused_after(true, &case).await;
        assert_eq!(last, "agent_commands", "{case}");
    }
    // A recovery without the recorded start cannot tell which operation admitted the command.
    let mut unknown = recovered(vec![]);
    unknown.fields = vec![];
    let error = unknown.read(true).await.error();
    assert!(matches!(error, SandboxStoreError::Corrupt(_)), "{error:?}");
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable replica set"]
async fn a_stored_recovery_attaches_with_its_waiting_command() {
    let rows = recovered(vec![("status", Some("pending_startup".into()))]);
    let db = database_of(&rows).await;
    let set = async |rows: &str, (field, value): Damage| {
        let change = doc! {"$set": {field: value.unwrap()}};
        let rows = db.collection::<Document>(rows);
        let written = rows.update_one(doc! {}, change).await.unwrap();
        assert_eq!(written.modified_count, 1);
    };
    assert!(!is_witnessed(&rows, &db).await);
    // The release of the recovery lets the waiting command run.
    set("agent_commands", ("status", Some("queued".into()))).await;
    assert!(is_witnessed(&rows, &db).await);
    let own = released_command(&rows.startup.claim);
    let fence = own.get("startup_release_fence").cloned();
    for (damage, repair) in [
        (recovery_operation(), rows.command[0].clone()),
        (
            ("startup_release_fence", Some(3_i64.into())),
            ("startup_release_fence", fence),
        ),
    ] {
        let case = format!("{damage:?}");
        set("agent_commands", damage).await;
        assert!(!is_witnessed(&rows, &db).await, "{case}");
        set("agent_commands", repair).await;
        assert!(is_witnessed(&rows, &db).await, "{case} is repaired");
    }
    let origin = doc! {"op_id": "start-original", "originating_fence": 7_i64};
    let damaged = ("startup_command_origin", Some(origin.into()));
    set("agents", damaged).await;
    let startup = Some((&rows.startup.claim, &rows.startup.proof));
    let source = rows.source(CoreStore::new(db.clone()), &Steps::default());
    let read = source.read(&rows.startup.owner, startup).await;
    assert!(matches!(read, Err(SandboxStoreError::Corrupt(_))));
    db.drop().await.unwrap();
}

/// Keep these rows in a database of their own, which the test drops.
async fn database_of(rows: &Rows) -> mongodb::Database {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB replica set");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let name = uuid::Uuid::new_v4().simple().to_string();
    let db = client.database(&format!("attachment_witness_{name}"));
    for (name, row) in rows.stored() {
        let collection = db.collection::<Document>(name);
        collection.insert_one(row).await.unwrap();
    }
    db
}

/// Tell whether the startup of these rows is attached from what the database holds now.
async fn is_witnessed(rows: &Rows, db: &mongodb::Database) -> bool {
    let startup = Some((&rows.startup.claim, &rows.startup.proof));
    let source = rows.source(CoreStore::new(db.clone()), &Steps::default());
    let read = source.read(&rows.startup.owner, startup).await;
    read.unwrap().is_some()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable replica set"]
async fn a_stored_first_command_needs_a_positive_release() {
    let rows = with_command();
    let db = database_of(&rows).await;
    let commands = db.collection::<Document>("agent_commands");
    let id = doc! {"_id": "command-1"};
    let witnessed = || is_witnessed(&rows, &db);
    assert!(witnessed().await);
    let own = released_command(&rows.startup.claim);
    for (field, value) in unproved_releases(&own) {
        let case = format!("{field} {value:?}");
        let change = match value {
            Some(value) => doc! {"$set": {field: value}},
            None => doc! {"$unset": {field: ""}},
        };
        commands.update_one(id.clone(), change).await.unwrap();
        assert!(!witnessed().await, "{case}");
        commands.replace_one(id.clone(), own.clone()).await.unwrap();
        assert!(witnessed().await, "{case} is repaired");
    }
    commands.delete_one(id).await.unwrap();
    assert!(!witnessed().await);
    db.drop().await.unwrap();
}

#[tokio::test]
async fn a_startup_proves_its_agent_and_its_worktree() {
    let mut other = rows();
    other.startup.proof.conversation_id = "other".into();
    let last = other.refused_after(true, "another startup");
    assert_eq!(last.await, "agents");
    let corrupt = rows();
    let corrupt = Rows {
        startup: corrupt.startup.with("startup_ready_receipt.proof", None),
        ..corrupt
    };
    assert_eq!(corrupt.read(true).await.error(), invalid());
    let changes: [fn(&mut Worktree); 3] = [
        |tree| tree.path = "/home/cma/workspace-test/.worktrees/other".into(),
        |tree| tree.branch = "cma/other".into(),
        |tree| tree.base_commit = "other".into(),
    ];
    for (at, change) in changes.into_iter().enumerate() {
        let case = format!("place {at}");
        let mut moved = rows();
        change(&mut moved.worktree);
        assert_eq!(moved.refused_after(true, &case).await, "worktrees");
        let mut later = rows();
        change(&mut later.worktree);
        assert!(matches!(later.read(false).await.witness, Ok(Some(_))));
    }
}

pub(super) fn checkpoint(stream: Option<&str>) -> AgentMessageCheckpoint {
    AgentMessageCheckpoint {
        version: 1,
        update_id: LATER.into(),
        update_fingerprint: "a".repeat(64),
        native_conversation_id: "conversation-fixture".into(),
        runtime_generation: 8,
        active_turn: None,
        after_seq: 7,
        assembly: Default::default(),
        outcome: AgentUpdateOutcome {
            appended: Vec::new(),
            turn_closed: false,
        },
        output: stream.map(|stream| layer3_adapter::RuntimeOutputSource {
            stream_id: stream.into(),
            cursor: 3,
            native_conversation_id: "conversation-fixture".into(),
            payload_sha256: "e".repeat(64),
        }),
    }
}

/// Rows whose attachment names this stream beside the given checkpoint.
fn observed(pinned: Option<&str>, checkpoint: &AgentMessageCheckpoint) -> Rows {
    let mut rows = rows();
    let pinned = pinned.map_or(Bson::Null, Bson::from);
    rows.startup.attachment.insert("stream_id", pinned);
    rows.fields = vec![(CHECKPOINT, Some(record_bson(checkpoint).unwrap()))];
    rows
}

#[tokio::test]
async fn a_checkpoint_names_the_stream_of_its_generation() {
    let named = checkpoint(Some(LATER));
    let taken = |read: Read| read.stream();
    let free = observed(None, &named).read(false).await;
    assert_eq!(taken(free).as_deref(), Some(LATER));
    let same = observed(Some(LATER), &named).read(false).await;
    assert_eq!(taken(same).as_deref(), Some(LATER));
    let other = observed(Some(PINNED), &named).read(false).await;
    assert_eq!(other.error(), invalid());
    // A checkpoint without an output and one of another position leave the attachment alone.
    let mut old = named.clone();
    old.runtime_generation = 7;
    let mut later = named.clone();
    later.after_seq = 8;
    for unused in [checkpoint(None), old, later] {
        for pinned in [None, Some(PINNED)] {
            let read = observed(pinned, &unused).read(false).await;
            assert_eq!(taken(read).as_deref(), pinned);
        }
    }
    // After a reopen the generation must reach the provisioning of the new runtime.
    for (provision, expected) in [(8_i64, Some(LATER)), (9, None)] {
        let mut reopened = observed(None, &named);
        reopened.sandbox.name = "reopened".into();
        let runtime = reopened.sandbox.runtime.as_mut().unwrap();
        runtime.provision_generation = Some(provision as u64);
        let attachment = &mut reopened.startup.attachment;
        attachment.insert("provision_generation", provision);
        assert_eq!(taken(reopened.read(false).await).as_deref(), expected);
    }
    let mut corrupt = rows();
    corrupt.fields = vec![(CHECKPOINT, Some(Bson::Null))];
    assert_eq!(
        corrupt.read(false).await.error(),
        SandboxStoreError::Corrupt("invalid agent message checkpoint".into())
    );
}

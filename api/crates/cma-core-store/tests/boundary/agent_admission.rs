//! The helpers of one Agent admission: counters, keys, first input and insert errors.
use super::{
    mongo_peer::{found, Peer},
    retained_decisions,
};
use cma_core_store::{
    agent_admission::{rules::*, *},
    agent_admission_errors::ApplyError,
};
use layer2_core::sandbox::{
    agent_io::AgentCommand,
    store::{AgentAdmission, SandboxStoreError},
    FirstMessagePurpose, FirstMessageRecord,
};
use mongodb::{
    bson::{doc, Bson, Document, Timestamp},
    error::{Error, UNKNOWN_TRANSACTION_COMMIT_RESULT},
};

const NOW: &str = "2026-09-05T00:00:00Z";

pub(super) fn first_message(text: &str) -> FirstMessageRecord {
    FirstMessageRecord::new("create-fixture".into(), text.into(), NOW.into()).unwrap()
}

/// The request that created the fixture Agent.
pub(super) fn request() -> AgentAdmission {
    let agent = retained_decisions::agent();
    AgentAdmission {
        binding: None,
        created_by: None,
        owner: agent.owner,
        workspace_id: agent.workspace_id,
        agent_id: agent.id,
        worktree_id: agent.worktree_id,
        profile: agent.profile,
        capabilities: agent.capabilities,
        title: agent.title,
        first_message: None,
        origin: agent.origin,
        creation_key: agent.creation_key,
        event_at: NOW.into(),
    }
}

/// The driver error of an answer with this code and, on demand, the label of an unknown commit.
async fn driver_error(code: i32, unresolved: bool) -> Error {
    let labels: &[&str] = if unresolved {
        &[UNKNOWN_TRANSACTION_COMMIT_RESULT]
    } else {
        &[]
    };
    let answer = doc! {
        "ok": 0, "code": code, "codeName": "Fixture", "errmsg": "insert fixture",
        "errorLabels": labels.to_vec(),
    };
    let peer = Peer::start(move |_| Some(answer.clone())).await;
    let database = peer.client.database("peer_fixture");
    let error = database.run_command(doc! {"ping": 1}).await.unwrap_err();
    assert_eq!(
        error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT),
        unresolved
    );
    error
}

fn named(error: ApplyError) -> &'static str {
    match error {
        ApplyError::Domain(SandboxStoreError::Duplicate) => "duplicate",
        ApplyError::Domain(SandboxStoreError::SequenceConflict) => "sequence",
        ApplyError::AgentDuplicate => "agent",
        ApplyError::Driver(error) => {
            assert!(error.to_string().contains("insert fixture"));
            "driver"
        }
        ApplyError::Domain(other) => panic!("{other:?}"),
    }
}

#[test]
fn an_admission_takes_one_worktree_number_and_one_revision() {
    let (_, mut workspace) = super::control_lineage::parents();
    (workspace.next_worktree_number, workspace.revision) = (7, 41);
    let next = next_workspace(&workspace).ok().unwrap();
    assert_eq!((next.next_worktree_number, next.revision), (8, 42));
    let mut same = next.clone();
    (same.next_worktree_number, same.revision) = (7, 41);
    assert_eq!(same, workspace);
    for (number, revision) in [(u64::MAX, 41), (7, u64::MAX)] {
        (workspace.next_worktree_number, workspace.revision) = (number, revision);
        assert!(matches!(
            next_workspace(&workspace),
            Err(ApplyError::Domain(SandboxStoreError::Conflict))
        ));
    }
}

#[tokio::test]
async fn a_failed_insert_is_named_by_what_it_wrote() {
    for unresolved in [false, true] {
        let duplicate = driver_error(11_000, unresolved).await;
        let other = driver_error(8_000, unresolved).await;
        let log = if unresolved { "driver" } else { "sequence" };
        for (classify, name) in [
            (
                classify_aggregate_insert as fn(Error) -> ApplyError,
                "duplicate",
            ),
            (classify_agent_insert, "agent"),
            (classify_log_insert, log),
        ] {
            assert_eq!(named(classify(duplicate.clone())), name);
            assert_eq!(named(classify(other.clone())), "driver");
        }
    }
}

#[test]
fn the_reuse_key_names_the_owner_and_the_creation_key() {
    let admission = request();
    let id = binding_id(&admission).unwrap();
    assert_eq!(
        id,
        layer2_core::profiles::content_digest(&("owner", "create-fixture")).unwrap()
    );
    let mut same = admission.clone();
    same.title = Some("other title".into());
    same.workspace_id.0 = "wks_other".into();
    assert_eq!(binding_id(&same).unwrap(), id);
    let mut owner = admission.clone();
    owner.owner.0 = "other".into();
    let mut key = admission;
    key.creation_key = "other".into();
    assert_ne!(binding_id(&owner).unwrap(), id);
    assert_ne!(binding_id(&key).unwrap(), id);
}

#[test]
fn only_the_exact_artifact_counts() {
    assert_eq!(exact_artifact_matches(None, &"entry"), Ok(false));
    assert_eq!(exact_artifact_matches(Some(&"entry"), &"entry"), Ok(true));
    assert_eq!(
        exact_artifact_matches(Some(&"other"), &"entry"),
        Err(SandboxStoreError::SequenceConflict)
    );
}

#[test]
fn the_first_input_is_kept_as_evidence() {
    let mut admission = request();
    assert_eq!(input_evidence(&admission).unwrap(), Bson::Null);
    for (purpose, stored) in [
        (None, Bson::Null),
        (Some(FirstMessagePurpose::Setup), "setup".into()),
        (Some(FirstMessagePurpose::Task), "task".into()),
    ] {
        for desktop in [false, true] {
            let mut first = first_message("Build the fixture");
            (first.purpose, first.desktop) = (purpose, desktop);
            let digest = first.payload_sha256.clone();
            admission.first_message = Some(first);
            let command = AgentCommand::message("Build the fixture".into());
            assert_eq!(
                input_evidence(&admission).unwrap(),
                Bson::Document(doc! {
                    "purpose": stored.clone(),
                    "desktop": desktop,
                    "origin_key": "create-fixture",
                    "payload_sha256": digest,
                    "command_sha256": command.fingerprint().unwrap(),
                })
            );
        }
    }
}

#[test]
fn a_first_message_keeps_its_purpose_and_digest() {
    let mut message = first_message("Build the fixture");
    message.payload_sha256 = "digest of the text".into();
    for (purpose, named) in [
        (None, None),
        (Some(FirstMessagePurpose::Setup), Some(PromptPurpose::Setup)),
        (Some(FirstMessagePurpose::Task), Some(PromptPurpose::Task)),
    ] {
        // A new purpose does not compile here until this table names it.
        match purpose {
            None | Some(FirstMessagePurpose::Setup | FirstMessagePurpose::Task) => {}
        }
        message.purpose = purpose;
        let input = first_input(&message);
        assert_eq!(input.purpose, named);
        assert_eq!(input.payload, "digest of the text");
    }
}

#[test]
fn a_replay_must_carry_the_admitted_input() {
    let refused = Err(SandboxStoreError::AgentCreationConflict);
    let mut agent = retained_decisions::agent();
    let mut admission = request();
    let recorded =
        |admission: &AgentAdmission| doc! {ADMISSION_INPUT: input_evidence(admission).unwrap()};
    let without = recorded(&admission);
    assert_eq!(require_replay_input(&admission, &agent, &without), Ok(()));
    assert_eq!(require_replay_input(&admission, &agent, &doc! {}), Ok(()));

    admission.first_message = Some(first_message("Build the fixture"));
    let own = recorded(&admission);
    assert_eq!(require_replay_input(&admission, &agent, &own), Ok(()));
    assert_eq!(require_replay_input(&admission, &agent, &without), refused);
    assert_eq!(require_replay_input(&admission, &agent, &doc! {}), refused);

    agent.conversation.first_message = Some(first_message("Build the fixture"));
    assert_eq!(require_replay_input(&admission, &agent, &doc! {}), Ok(()));
    // The recorded evidence decides alone, also against an equal kept message.
    assert_eq!(require_replay_input(&admission, &agent, &without), refused);
    let kept = agent.conversation.first_message.as_mut().unwrap();
    kept.purpose = Some(FirstMessagePurpose::Setup);
    assert_eq!(require_replay_input(&admission, &agent, &doc! {}), refused);
    agent.conversation.first_message = Some(first_message("Another text"));
    assert_eq!(require_replay_input(&admission, &agent, &doc! {}), refused);
}

#[test]
fn the_first_command_has_one_identity_per_operation() {
    let agent = retained_decisions::agent();
    let (command, response) = command_ids_at("open-fixture", 3, &agent);
    let keys = layer2_core::DeterministicKeyTree::new("agt_fixture", "open-fixture", 3);
    assert_eq!(
        command.0,
        format!("cmd_{}", keys.supervisor_operation_key("first_command"))
    );
    assert_eq!(
        response.0,
        format!("resp_{}", keys.supervisor_operation_key("first_response"))
    );
    let mut other = agent.clone();
    other.id.0 = "agt_other".into();
    for (command_id, response_id) in [
        command_ids_at("other", 3, &agent),
        command_ids_at("open-fixture", 4, &agent),
        command_ids_at("open-fixture", 3, &other),
    ] {
        assert!(command_id.0 != command.0 && response_id.0 != response.0);
    }
}

#[tokio::test]
async fn evidence_is_read_in_the_snapshot_of_its_session() {
    assert!(session_reads_snapshot(Some((4, 1))) && !session_reads_snapshot(None));
    let peer = Peer::start(|command| found(command, vec![doc! {"_id": "evidence"}])).await;
    let rows = peer.client.database("peer_fixture").collection("evidence");
    let level = |command: &Document| {
        let concern = command.get_document("readConcern").ok();
        concern.and_then(|concern| concern.get_str("level").ok().map(str::to_owned))
    };
    let time = Timestamp {
        time: 4,
        increment: 1,
    };
    let start = peer.client.start_session().snapshot(true);
    let mut snapshot = start.snapshot_time(time).await.unwrap();
    let filter = doc! {"_id": "evidence"};
    let row = find_at_snapshot(&rows, filter.clone(), &mut snapshot).await;
    assert_eq!(row, Ok(Some(filter.clone())));
    let find = startup_evidence(&rows, filter.clone(), &snapshot);
    assert!(find.session(&mut snapshot).await.unwrap().is_some());
    let mut plain = peer.client.start_session().await.unwrap();
    let find = startup_evidence(&rows, filter.clone(), &plain);
    assert!(find.session(&mut plain).await.unwrap().is_some());
    let sent = peer.sent();
    let levels: Vec<_> = sent.iter().map(level).collect();
    assert_eq!(
        levels,
        [Some("snapshot".into()), Some("snapshot".into()), None]
    );
    for command in sent {
        assert_eq!(command.get_document("filter").unwrap(), &filter);
    }
}

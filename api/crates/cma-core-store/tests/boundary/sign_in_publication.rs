//! The sign-in state of a Sandbox follows the publication of its Agent.
use super::mongo_peer::{found, Peer};
use cma_core_store::{
    agent_admission_errors::ApplyError,
    agent_worker_transaction::sign_in::{
        apply,
        rules::{reads_parent, written_parent},
        SignInWrite,
    },
    work_lease_update::{replacement, OWN_RUNTIME_VERSIONS},
    work_schema::envelope::query,
    DOCUMENT_SCHEMA_VERSION,
};
use layer2_core::profiles::ModelAccess;
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind},
    store::{AgentWorkMutation, SandboxStoreError},
    Agent, AgentCleanupDebt, AgentLogKind, AgentStatus, Sandbox, SandboxSignInState, SandboxStatus,
};
use mongodb::bson::{doc, serialize_to_bson, Bson, Document};
use std::sync::atomic::{AtomicUsize, Ordering};

const AT: &str = "2026-09-05T00:31:00Z";
const STATUSES: [AgentStatus; 11] = [
    AgentStatus::Starting,
    AgentStatus::Ready,
    AgentStatus::Working,
    AgentStatus::WaitingApproval,
    AgentStatus::Paused,
    AgentStatus::Stopping,
    AgentStatus::Stopped,
    AgentStatus::Restarting,
    AgentStatus::Deleting,
    AgentStatus::Failed,
    AgentStatus::Deleted,
];
const STATES: [SandboxSignInState; 3] = [
    SandboxSignInState::NotRequired,
    SandboxSignInState::Required,
    SandboxSignInState::Complete,
];

/// An Agent whose worker has asked the runtime to open the conversation.
fn starting() -> Agent {
    let mut agent = super::retained_decisions::agent();
    agent.status = AgentStatus::Starting;
    let mut lease = ActiveOpLease::successor(
        None,
        "operation".into(),
        MajorOpKind::StartAgent,
        "worker".into(),
        1_000,
    )
    .unwrap();
    // The year 2100, so the real clock never reaches it.
    lease.lease_until_ms = 4_102_444_800_000;
    lease.deadline_at_ms = 4_102_444_805_000;
    let open = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    let debt = AgentCleanupDebt::open(open.as_str().into(), "a".repeat(64));
    agent.work.cleanup_debt = vec![debt];
    agent.hydrate_operation_lease(Some(lease));
    agent
}

fn request() -> AgentLogKind {
    AgentLogKind::SignInRequired {
        url: "https://login.example.test/device".into(),
        code: None,
        message: None,
    }
}

fn publication(current: &Agent, next: Agent, agent_logs: Vec<AgentLogKind>) -> AgentWorkMutation {
    AgentWorkMutation {
        expected_agent_revision: current.revision,
        holder: "worker".into(),
        fence: current.operation_fence(),
        agent: next,
        worktree: None,
        appended_at: AT.into(),
        sandbox_event: None,
        agent_logs,
    }
}

/// The worker reports that the owner has to sign in.
fn asked(current: &Agent) -> AgentWorkMutation {
    publication(current, current.clone(), vec![request()])
}

/// The worker reports that the Agent is ready.
fn finished(current: &Agent) -> AgentWorkMutation {
    let mut next = current.clone();
    next.status = AgentStatus::Ready;
    next.hydrate_operation_lease(None);
    publication(current, next, vec![AgentLogKind::Deleted])
}

/// The row carries what these tests vary; the application decodes its own Sandbox rows.
fn read_sandbox(row: &Document) -> Result<Sandbox, SandboxStoreError> {
    let corrupt = |_| SandboxStoreError::Corrupt("sandbox fixture".into());
    let mut sandbox = super::retained_decisions::sandbox();
    sandbox.status = SandboxStatus::Active;
    sandbox.revision = row.get_i64("revision").map_err(corrupt)? as u64;
    sandbox.credential.sign_in = STATES[row.get_i32("state").map_err(corrupt)? as usize];
    if row.get_bool("own").map_err(corrupt)? {
        sandbox.profile.content.model_access = ModelAccess::OwnCredentials;
    }
    Ok(sandbox)
}

fn fields(sandbox: &Sandbox) -> Result<Document, SandboxStoreError> {
    let state = STATES.iter().position(|s| *s == sandbox.credential.sign_in);
    Ok(doc! {"revision": sandbox.revision as i64, "state": state.unwrap() as i32})
}

fn refused(_: &Sandbox) -> Result<Document, SandboxStoreError> {
    Err(SandboxStoreError::Corrupt("written fixture".into()))
}

/// A Sandbox at revision 7 with this place in `STATES`.
fn row(state: i32) -> Document {
    doc! {"_id": "sbx_lifecycle", "revision": 7_i64, "state": state, "own": true}
}

struct Attempt {
    answer: Result<Option<SignInWrite>, ApplyError>,
    sent: Vec<Document>,
}

/// Publish against this stored Sandbox. The updates match these numbers of rows in turn.
async fn attempt(
    current: &Agent,
    mutation: &AgentWorkMutation,
    stored: Option<Document>,
    fields: fn(&Sandbox) -> Result<Document, SandboxStoreError>,
    counts: [i32; 2],
) -> Attempt {
    let updates = AtomicUsize::new(0);
    let peer = Peer::start(move |command| {
        if command.contains_key("find") {
            return found(command, stored.iter().cloned().collect());
        }
        command.get_str("update").ok()?;
        let count = counts[updates.fetch_add(1, Ordering::Relaxed)];
        Some(doc! {"ok": 1, "n": count, "nModified": count})
    })
    .await;
    let mut session = peer.client.start_session().await.unwrap();
    let store = peer.store();
    let answer = apply(
        &store,
        current,
        mutation,
        read_sandbox,
        fields,
        &mut session,
    )
    .await;
    Attempt {
        answer,
        sent: peer.sent(),
    }
}

fn domain(answer: Result<Option<SignInWrite>, ApplyError>) -> SandboxStoreError {
    match answer {
        Err(ApplyError::Domain(error)) => error,
        Err(ApplyError::Driver(error)) => panic!("{error}"),
        Err(ApplyError::AgentDuplicate) => panic!("no Agent is inserted here"),
        Ok(_) => panic!("the publication was accepted"),
    }
}

/// The three commands of a write: read, raise the fence, replace.
fn assert_written(attempt: Attempt, state: SandboxSignInState, revision: u64) {
    let write = attempt.answer.ok().unwrap().unwrap();
    assert_eq!(write.previous_revision, 7);
    assert_eq!(write.sandbox.revision, revision);
    assert_eq!(write.sandbox.credential.sign_in, state);
    let sent = attempt.sent;
    assert_eq!(sent.len(), 3);
    assert_eq!(sent[0].get_str("find").unwrap(), "sandboxes");
    assert_eq!(
        sent[0].get_document("filter").unwrap(),
        &doc! {"_id": "sbx_lifecycle"}
    );
    let next = replacement(fields(&write.sandbox).unwrap(), OWN_RUNTIME_VERSIONS);
    let changes = [
        Bson::Document(doc! {"$inc": {"runtime_writer_claim_fence": 1_i64}}),
        serialize_to_bson(&next).unwrap(),
    ];
    for (command, expected) in sent[1..].iter().zip(changes) {
        assert_eq!(command.get("lsid"), sent[0].get("lsid"));
        assert_eq!(command.get_str("update").unwrap(), "sandboxes");
        let updates = command.get_array("updates").unwrap();
        assert_eq!(updates.len(), 1);
        let update = updates[0].as_document().unwrap();
        assert_eq!(update.get("u").unwrap(), &expected);
        let mut filter = query(doc! {
            "_id": "sbx_lifecycle",
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "revision": 7_i64,
        });
        filter.insert("ledger_maintenance", doc! {"$exists": false});
        assert_eq!(update.get_document("q").unwrap(), &filter);
    }
}

#[test]
fn a_request_or_a_finished_start_reads_the_sandbox() {
    for before in STATUSES {
        for after in STATUSES {
            let finished = before == AgentStatus::Starting && after == AgentStatus::Ready;
            assert!(reads_parent(true, before, after), "{before:?} {after:?}");
            assert_eq!(reads_parent(false, before, after), finished);
        }
    }
}

#[tokio::test]
async fn only_a_single_sign_in_event_is_a_request() {
    let mut publications = vec![
        ("none", vec![], false),
        ("two requests", vec![request(), request()], false),
        ("after", vec![AgentLogKind::Deleted, request()], false),
        ("before", vec![request(), AgentLogKind::Deleted], false),
    ];
    for (name, event) in super::agent_log_events::every_event() {
        publications.push((name, vec![event], name == "SignInRequired"));
    }
    assert_eq!(publications.iter().filter(|(.., asks)| *asks).count(), 1);
    // This Agent runs already, so the Sandbox is read for a request only, and Layer 2 refuses it.
    let mut current = starting();
    current.status = AgentStatus::Working;
    for (name, events, asks) in publications {
        let mutation = publication(&current, current.clone(), events);
        let attempt = attempt(&current, &mutation, Some(row(0)), fields, [1, 1]).await;
        if asks {
            assert_eq!(domain(attempt.answer), SandboxStoreError::Conflict);
            assert_eq!(attempt.sent.len(), 1, "{name}");
        } else {
            assert!(attempt.answer.ok().unwrap().is_none(), "{name}");
            assert!(attempt.sent.is_empty(), "{name}");
        }
    }
}

#[tokio::test]
async fn a_sign_in_request_always_writes_the_sandbox() {
    let current = starting();
    let mutation = asked(&current);
    for (state, revision) in [(0, 8), (1, 7), (2, 8)] {
        let attempt = attempt(&current, &mutation, Some(row(state)), fields, [1, 1]).await;
        assert_written(attempt, SandboxSignInState::Required, revision);
    }
    // A revision that no row can hold ends the publication before the first write.
    let mut stored = row(1);
    stored.insert("revision", i64::MIN);
    let attempt = attempt(&current, &mutation, Some(stored), fields, [1, 1]).await;
    assert_eq!(domain(attempt.answer), SandboxStoreError::Conflict);
    assert_eq!(attempt.sent.len(), 1);
}

#[tokio::test]
async fn a_finished_start_writes_only_a_changed_sandbox() {
    assert_eq!(written_parent(Some(8), 7, false), Some(8));
    assert_eq!(written_parent(Some(8), 7, true), Some(8));
    assert_eq!(written_parent(None, 7, true), Some(7));
    assert_eq!(written_parent(None, 7, false), None);

    let current = starting();
    let mutation = finished(&current);
    for state in [0, 1] {
        let attempt = attempt(&current, &mutation, Some(row(state)), fields, [1, 1]).await;
        assert_written(attempt, SandboxSignInState::Complete, 8);
    }
    // Nothing changes for a completed sign-in, nor for a Sandbox without own credentials.
    let mut managed = row(1);
    managed.insert("own", false);
    for stored in [row(2), managed] {
        let attempt = attempt(&current, &mutation, Some(stored), fields, [1, 1]).await;
        assert!(attempt.answer.ok().unwrap().is_none());
        assert_eq!(attempt.sent.len(), 1);
    }
}

#[tokio::test]
async fn a_sandbox_that_moved_on_is_a_conflict() {
    let current = starting();
    for mutation in [asked(&current), finished(&current)] {
        for (counts, sent) in [([0, 1], 2), ([1, 0], 3)] {
            let attempt = attempt(&current, &mutation, Some(row(1)), fields, counts).await;
            assert_eq!(domain(attempt.answer), SandboxStoreError::Conflict);
            assert_eq!(attempt.sent.len(), sent, "{counts:?}");
        }
    }
}

#[tokio::test]
async fn a_sandbox_that_cannot_be_read_or_written_ends_the_publication() {
    let current = starting();
    let mutation = asked(&current);
    let missing = attempt(&current, &mutation, None, fields, [1, 1]).await;
    assert_eq!(domain(missing.answer), SandboxStoreError::NotFound);
    assert_eq!(missing.sent.len(), 1);

    let unreadable = Some(doc! {"_id": "sbx_lifecycle"});
    let read = attempt(&current, &mutation, unreadable, fields, [1, 1]).await;
    let error = SandboxStoreError::Corrupt("sandbox fixture".into());
    assert_eq!(domain(read.answer), error);
    assert_eq!(read.sent.len(), 1);

    let written = attempt(&current, &mutation, Some(row(0)), refused, [1, 1]).await;
    let error = SandboxStoreError::Corrupt("written fixture".into());
    assert_eq!(domain(written.answer), error);
    assert_eq!(written.sent.len(), 1);
}

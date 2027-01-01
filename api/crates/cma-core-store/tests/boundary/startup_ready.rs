//! A started Agent becomes ready with its proof, and its publication ends its lease.
use super::{
    agent_startup_projection::starting,
    command_row_authority::command,
    mongo_peer::{found, Peer},
    startup_open_codec::payload,
    startup_parents::live,
};
use cma_core_store::{
    agent_worker_transaction::startup_ready::{rules::*, *},
    guarded::{FenceCheck, GuardedWriteError, TransitionOutcome},
    sandbox_storage::{agent_records::agent_document, event_append::EventAppendError},
    startup_open::{startup_open_provenance, RESOLVED_SKILLS},
    worktrees::worktree_replacement_fields,
};
use cma_kit_mongo::record_bson;
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use futures_util::future::BoxFuture;
use layer2_core::{
    ids::{AgentCommandId, AgentId, SandboxId},
    profiles::content_digest,
    sandbox::{
        store::{AgentStartupClaim, AgentStartupPublication, AgentStartupReady, SandboxStoreError},
        Agent, AgentLogKind, AgentStatus, SandboxEvent, SandboxEventKind, Worktree, WorktreeStatus,
    },
};
use layer3_adapter::wire::v4::OpenAgentCompletePayload;
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession,
};
use std::sync::Mutex;

pub(super) const AT: &str = "2026-09-05T00:03:00Z";

/// A claimed startup whose Worktree has no commit yet.
pub(super) fn claim() -> AgentStartupClaim {
    let mut claim = live(starting().0);
    claim.receiver_epoch = None;
    claim.worktree.base_commit = String::new();
    claim.agent.updated_at = "2026-09-05T00:02:00Z".into();
    claim
}

fn request(claim: &AgentStartupClaim) -> OpenAgentCompletePayload {
    let mut request = payload(claim);
    request.resources.base = claim.workspace.resolved_commit.clone().unwrap();
    request.resources.skills.clear();
    request
}

/// What the runtime proved for the request of this claim.
pub(super) fn proof(claim: &AgentStartupClaim) -> AgentStartupReady {
    let effect = claim.lease.effect_keys(claim.agent.id.as_str());
    let effect = effect.supervisor_operation_key("open_agent_complete");
    AgentStartupReady {
        agent_id: claim.agent.id.clone(),
        effect_key: effect.to_string(),
        open_request_sha256: content_digest(&request(claim)).unwrap(),
        authority_fence: claim.lease.op_fence,
        runtime_generation: 1,
        conversation_id: "conversation".into(),
        worktree_path: claim.worktree.path.clone(),
        worktree_branch: format!("cma/{}-{effect}", claim.worktree.name),
        worktree_base_commit: claim.workspace.resolved_commit.clone().unwrap(),
    }
}

/// The stored row of this startup after its request was sent.
pub(super) fn sent_row(claim: &AgentStartupClaim) -> Document {
    let mut row = agent_document(&claim.agent).unwrap();
    let provenance = startup_open_provenance(claim).unwrap();
    row.extend(doc! {
        "op_lease": record_bson(&claim.lease).unwrap(),
        "startup_receiver_epoch": Bson::Null,
        "startup_open_payload": record_bson(&request(claim)).unwrap(),
        "startup_open_provenance": record_bson(&provenance).unwrap(),
    });
    row
}

fn state(
    row: &Document,
    current: &Agent,
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
) -> Result<Option<ReadyState>, GuardedWriteError> {
    let source = (row, current, &claim.worktree);
    ready_state(source, claim, proof, AT, |_, _| Ok::<_, ()>(()))
}

pub(super) fn ready(claim: &AgentStartupClaim) -> ReadyState {
    let state = state(&sent_row(claim), &claim.agent, claim, &proof(claim));
    state.unwrap().unwrap()
}

#[test]
fn only_the_executing_start_is_proved() {
    let asked = AskedOpen {
        kind: MajorOpKind::StartAgent,
        phase: OpExecPhase::Executing,
        agent: "agent",
        effect: "effect",
        fence: 4,
        generation: Some(7),
    };
    let proved = ProvedOpen {
        agent: "agent",
        effect: "effect",
        fence: 4,
        generation: 8,
    };
    assert!(open_proved(&proved, &asked));
    let first = AskedOpen {
        generation: None,
        ..asked
    };
    assert!(!open_proved(&proved, &first));
    assert!(open_proved(
        &ProvedOpen {
            generation: 1,
            ..proved
        },
        &first
    ));
    for other in [
        ProvedOpen {
            agent: "other",
            ..proved
        },
        ProvedOpen {
            effect: "other",
            ..proved
        },
        ProvedOpen { fence: 5, ..proved },
        ProvedOpen {
            generation: 7,
            ..proved
        },
    ] {
        assert!(!open_proved(&other, &asked), "{other:?}");
    }
    for other in [
        AskedOpen {
            kind: MajorOpKind::RestartAgent,
            ..asked
        },
        AskedOpen {
            phase: OpExecPhase::FencingRollback,
            ..asked
        },
        AskedOpen {
            generation: Some(u64::MAX),
            ..asked
        },
    ] {
        assert!(!open_proved(&proved, &other), "{other:?}");
    }

    let claim = claim();
    let whole = proof(&claim);
    assert!(valid_ready_proof(&claim, &whole));
    let changes: [fn(&mut AgentStartupReady); 13] = [
        |proof| proof.agent_id = AgentId("other".into()),
        |proof| proof.effect_key.push('0'),
        |proof| proof.authority_fence += 1,
        |proof| proof.runtime_generation += 1,
        |proof| proof.open_request_sha256 = "A".repeat(64),
        |proof| proof.open_request_sha256 = "a".repeat(63),
        |proof| proof.conversation_id.clear(),
        |proof| proof.conversation_id.push(' '),
        |proof| proof.conversation_id.push('\u{7}'),
        |proof| proof.conversation_id = "c".repeat(513),
        |proof| proof.worktree_path.push('x'),
        |proof| proof.worktree_branch = "cma/wt-1".into(),
        |proof| proof.worktree_base_commit = "other".into(),
    ];
    for (at, change) in changes.into_iter().enumerate() {
        let mut proof = whole.clone();
        change(&mut proof);
        assert!(!valid_ready_proof(&claim, &proof), "change {at}");
    }
    let changes: [fn(&mut AgentStartupClaim); 4] = [
        |claim| claim.lease.phase = OpExecPhase::FencingRollback,
        |claim| claim.workspace.resolved_commit = None,
        |claim| claim.worktree.base_commit = "older".into(),
        |claim| claim.agent.conversation.runtime_generation = Some(1),
    ];
    for (at, change) in changes.into_iter().enumerate() {
        let mut claim = claim.clone();
        change(&mut claim);
        assert!(!valid_ready_proof(&claim, &whole), "change {at}");
    }
}

#[test]
fn a_worktree_starts_at_the_resolved_commit() {
    let tree = CheckedOut {
        path: "/tree",
        branch: "branch",
        base: "commit",
    };
    let opened = |resolved, stored| tree_opened(&tree, "/tree", "branch", resolved, stored);
    assert!(opened(Some("commit"), ""));
    assert!(opened(Some("commit"), "commit"));
    assert!(!opened(Some("commit"), "older"));
    assert!(!opened(Some("older"), ""));
    assert!(!opened(None, ""));
    assert!(!tree_opened(&tree, "/other", "branch", Some("commit"), ""));
    assert!(!tree_opened(&tree, "/tree", "other", Some("commit"), ""));
}

#[test]
fn a_changed_request_is_not_published() {
    let sent = OpenRequest {
        operation: "operation",
        agent: "agent",
        workspace: "workspace",
        worktree: "worktree",
        base: "base",
        digest: "digest",
    };
    assert!(request_proved(true, &sent, &sent));
    assert!(!request_proved(false, &sent, &sent));
    let changes: [fn(&mut OpenRequest<'static>); 6] = [
        |sent| sent.operation = "other",
        |sent| sent.agent = "other",
        |sent| sent.workspace = "other",
        |sent| sent.worktree = "other",
        |sent| sent.base = "other",
        |sent| sent.digest = "other",
    ];
    for change in changes {
        let mut other = sent;
        change(&mut other);
        assert!(!request_proved(true, &other, &sent), "{other:?}");
    }

    let claim = claim();
    let (row, proof) = (sent_row(&claim), proof(&claim));
    let refused = |row: &Document, claim: &AgentStartupClaim, proof: &AgentStartupReady| {
        let state = state(row, &claim.agent, claim, proof);
        assert!(state.unwrap().is_none());
    };
    for field in ["startup_open_payload", "startup_open_provenance"] {
        for value in [None, Some(Bson::Null), Some(Bson::from("damaged"))] {
            let mut row = row.clone();
            match value {
                Some(value) => row.insert(field, value),
                None => row.remove(field),
            };
            refused(&row, &claim, &proof);
        }
    }
    let changes: [fn(&mut OpenAgentCompletePayload); 6] = [
        |sent| sent.rt_op_id.push('0'),
        |sent| sent.resources.agent_id = serde_json::from_value("other".into()).unwrap(),
        |sent| sent.resources.worktree.workspace.push('x'),
        |sent| sent.resources.worktree.name.push('x'),
        |sent| sent.resources.base = "other".into(),
        |sent| sent.launch.program.push('x'),
    ];
    for change in changes {
        let mut sent = request(&claim);
        change(&mut sent);
        let mut row = row.clone();
        row.insert("startup_open_payload", record_bson(&sent).unwrap());
        refused(&row, &claim, &proof);
    }
    let mut other = claim.clone();
    other.sandbox.runtime = None;
    refused(&row, &other, &proof);
}

#[test]
fn a_ready_agent_keeps_its_original_open() {
    let claim = claim();
    let proof = proof(&claim);
    let ready = ready(&claim);
    let (next, tree) = (&ready.next, &ready.tree);
    assert_eq!(next.status, AgentStatus::Ready);
    assert!(next.work.is_settled());
    assert_eq!(next.updated_at, AT);
    assert_eq!(
        next.conversation.conversation_id.as_deref(),
        Some("conversation")
    );
    assert_eq!(next.conversation.runtime_generation, Some(1));
    assert_eq!(next.work.resolved_skills, Some(vec![]));
    assert!(next.work.original_open.is_some());
    assert_eq!(tree.status, WorktreeStatus::Ready);
    assert_eq!(tree.branch, proof.worktree_branch);
    assert_eq!(tree.base_commit, proof.worktree_base_commit);

    // Both entries follow the position that the transaction read.
    let logs = [
        AgentLogKind::ConversationOpened {
            conversation_id: "conversation".into(),
            runtime_generation: 1,
        },
        AgentLogKind::StatusChanged {
            from: AgentStatus::Starting,
            to: AgentStatus::Ready,
        },
    ];
    assert_eq!(ready.logs.clone().map(|entry| entry.kind), logs);
    assert_eq!(ready.logs.clone().map(|entry| entry.seq), [2, 3]);
    assert_eq!(next.conversation.last_seq, 3);
    let end = ready_logs(&next.id, u64::MAX - 1, &proof, AT);
    assert!(matches!(end, Err(GuardedWriteError::Invalid(text)) if text.contains("overflow")));

    let receipt = &ready.receipt;
    let fields = [
        "operation_id",
        "originating_fence",
        "open_request_sha256",
        "open_provenance",
        "resolved_skills",
        "worktree_source",
        "owner_member",
        "receiver_epoch",
        "agent_created_at",
        "proof",
        "worktree",
        "first_command",
        "first_command_hold",
        "claim_log_head",
        "source_log_head",
        "logs",
    ];
    assert!(receipt.keys().eq(&fields));
    assert_eq!(receipt.get("worktree"), Some(&record_bson(tree).unwrap()));
    assert_eq!(
        receipt.get("logs"),
        Some(&record_bson(&ready.logs).unwrap())
    );
    assert_eq!(receipt.get_i64("source_log_head").unwrap(), 1);
    assert_eq!(ready.attachment.get_i64("authority_fence").unwrap(), 1);
}

#[test]
fn a_later_change_keeps_its_time() {
    assert!(changed_later(Some(8), Some(7)));
    assert!(!changed_later(Some(7), Some(7)));
    assert!(!changed_later(Some(6), Some(7)));
    assert!(changed_later(Some(6), None));
    assert!(!changed_later(None, Some(7)));
    assert!(!changed_later(None, None));

    let claim = claim();
    let mut current = claim.agent.clone();
    current.updated_at = "2026-09-05T00:04:00Z".into();
    let state = state(&sent_row(&claim), &current, &claim, &proof(&claim));
    let ready = state.unwrap().unwrap();
    assert_eq!(ready.at, "2026-09-05T00:04:00Z");
    assert_eq!(ready.next.updated_at, ready.at);
    assert_eq!(ready.logs[1].appended_at, ready.at);
}

#[test]
fn each_answer_keeps_its_name() {
    for (answer, name) in [
        (ReadyAnswer::Committed, AgentStartupPublication::Committed),
        (ReadyAnswer::Replayed, AgentStartupPublication::Replayed),
        (ReadyAnswer::Unresolved, AgentStartupPublication::Unresolved),
        (ReadyAnswer::StaleFence, AgentStartupPublication::StaleFence),
        (ReadyAnswer::Superseded, AgentStartupPublication::Superseded),
    ] {
        assert_eq!(AgentStartupPublication::from(answer), name);
    }
}

#[test]
fn a_later_fence_makes_a_claim_stale() {
    assert_eq!(fence_refusal(FenceCheck::Current), None);
    let stale = fence_refusal(FenceCheck::StaleFence);
    assert_eq!(stale, Some(ReadyAnswer::StaleFence));
    let ended = fence_refusal(FenceCheck::Superseded);
    assert_eq!(ended, Some(ReadyAnswer::Superseded));
}

#[test]
fn a_missed_write_names_its_reason() {
    assert_eq!(write_refusal(TransitionOutcome::Applied), None);
    let stale = write_refusal(TransitionOutcome::StaleFence);
    assert_eq!(stale, Some(ReadyAnswer::StaleFence));
    let ended = write_refusal(TransitionOutcome::Superseded);
    assert_eq!(ended, Some(ReadyAnswer::Superseded));
}

/// The calls into the application, and how each of them ends.
#[derive(Default)]
struct Application {
    calls: Mutex<Vec<String>>,
    event: Option<fn() -> EventAppendError>,
    refuses_command: bool,
}

fn append_event<'a>(
    application: &'a Application,
    (sandbox, at): (&'a SandboxId, &'a str),
    kind: SandboxEventKind,
    _: &'a mut ClientSession,
) -> BoxFuture<'a, Result<SandboxEvent, EventAppendError>> {
    let call = format!("event {sandbox} {at}");
    application.calls.lock().unwrap().push(call);
    let event = SandboxEvent {
        sandbox_id: sandbox.clone(),
        seq: 7,
        appended_at: at.into(),
        kind,
    };
    let answer = application.event.map_or(Ok(event), |error| Err(error()));
    Box::pin(async { answer })
}

fn release<'a>(
    application: &'a Application,
    (agent, command): (&'a AgentId, &'a AgentCommandId),
    fence: u64,
    _: &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), GuardedWriteError>> {
    let call = format!("release {agent} {command} {fence}");
    application.calls.lock().unwrap().push(call);
    let refused = || GuardedWriteError::Invalid("command".into());
    let answer = (!application.refuses_command)
        .then_some(())
        .ok_or_else(refused);
    Box::pin(async { answer })
}

const STEPS: FinishSteps<Application> = FinishSteps {
    append_event,
    release,
};

type Ended = Result<AgentStartupPublication, GuardedWriteError>;

/// End this publication on a server where the write to one collection matches nothing.
async fn end(
    application: &Application,
    claim: &AgentStartupClaim,
    misses: Option<&'static str>,
    failure: Option<Document>,
) -> (Ended, Vec<Document>) {
    let peer = Peer::start(move |command| {
        if command.contains_key("find") {
            return found(command, vec![]);
        }
        let rows = command.get_str("update").ok()?;
        if let Some(failure) = &failure {
            return Some(failure.clone());
        }
        let matched = i32::from(misses != Some(rows));
        Some(doc! {"ok": 1, "n": matched, "nModified": matched})
    })
    .await;
    let ready = ready(claim);
    let mut session = peer.client.start_session().await.unwrap();
    let written = (&ready.next, &ready.tree, AT);
    let store = peer.store();
    let source = (application, &STEPS);
    let answer = store
        .finish_startup(source, claim, &claim.worktree, written, &mut session)
        .await;
    (answer.map(Into::into), peer.sent())
}

fn updates(sent: &[Document]) -> Vec<&str> {
    let names = sent.iter().filter_map(|sent| sent.get_str("update").ok());
    names.collect()
}

fn update(command: &Document) -> (&Document, &Document) {
    let update = &command.get_array("updates").unwrap()[0];
    let update = update.as_document().unwrap();
    let part = |name| update.get_document(name).unwrap();
    (part("q"), part("u"))
}

#[tokio::test]
async fn a_publication_ends_with_its_lease() {
    let superseded = AgentStartupPublication::Superseded;
    assert_eq!(finished(TransitionOutcome::Applied), ReadyAnswer::Committed);
    for missed in [TransitionOutcome::StaleFence, TransitionOutcome::Superseded] {
        assert_eq!(finished(missed), ReadyAnswer::Superseded);
    }

    let mut claim = claim();
    claim.first_command = Some(command().receipt);
    let application = Application::default();
    let (answer, sent) = end(&application, &claim, None, None).await;
    assert_eq!(answer.unwrap(), AgentStartupPublication::Committed);
    assert_eq!(updates(&sent), ["worktrees", "agents"]);
    let first = &claim.first_command.as_ref().unwrap().envelope.command_id;
    let calls = [
        format!("event {} {AT}", claim.agent.sandbox_id),
        format!("release {} {first} 1", claim.agent.id),
    ];
    assert_eq!(*application.calls.lock().unwrap(), calls);

    let (filter, change) = update(&sent[0]);
    let read: &Worktree = &claim.worktree;
    assert_eq!(
        filter,
        &doc! {
            "_id": read.id.as_str(), "document_schema_version": 1_i64,
            "workspace_id": read.workspace_id.as_str(), "sandbox_id": read.sandbox_id.as_str(),
            "owner": read.owner.as_str(), "name": &read.name, "status": "creating",
            "revision": 1_i64, "record.path": &read.path, "record.branch": &read.branch,
            "record.base_commit": "", "record.agent_id": "agt_fixture",
        }
    );
    let ready = ready(&claim);
    let fields = worktree_replacement_fields(&ready.tree).unwrap();
    assert_eq!(change, &doc! {"$set": fields});

    let change = update(sent.last().unwrap()).1;
    let set = change.get_document("$set").unwrap();
    let event = set.get_document("startup_ready_receipt.sandbox_event");
    assert_eq!(event.unwrap().get_i64("seq").unwrap(), 7);
    let revision = i64::try_from(ready.next.revision).unwrap();
    assert_eq!(
        set.get_document("agent_settled_operation").unwrap(),
        &doc! {
            "operation_id": &claim.lease.op_id, "op_fence": 1_i64,
            "observation_generation": revision,
        }
    );
    let removed = change.get_document("$unset").unwrap();
    let fields = [
        "op_lease.op_id",
        "op_lease.op_kind",
        "op_lease.owner_member",
        "op_lease.lease_until_ms",
        "op_lease.deadline_at_ms",
        "op_lease.phase",
        "op_lease.admitted_fence",
        "startup_receiver_epoch",
        "startup_open_payload",
        "startup_open_provenance",
        RESOLVED_SKILLS,
    ];
    assert!(removed.keys().eq(&fields));

    // A startup without a first command releases none.
    claim.first_command = None;
    let application = Application::default();
    let (answer, sent) = end(&application, &claim, Some("agents"), None).await;
    assert_eq!(answer.unwrap(), superseded);
    assert_eq!(updates(&sent), ["worktrees", "agents"]);
    assert_eq!(application.calls.lock().unwrap().len(), 1);
}

fn reason(answer: Ended) -> String {
    match answer {
        Err(GuardedWriteError::Invalid(reason)) => reason,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_lost_worktree_ends_the_publication() {
    let claim = claim();
    let application = Application::default();
    let (answer, sent) = end(&application, &claim, Some("worktrees"), None).await;
    let lost = "Agent startup publication lost Worktree authority";
    assert_eq!(reason(answer), lost);
    assert_eq!(updates(&sent), ["worktrees"]);
    let duplicate = doc! {"ok": 1, "n": 0, "writeErrors": [
        {"index": 0, "code": 11_000_i32, "errmsg": "E11000 duplicate key"},
    ]};
    let (answer, _) = end(&application, &claim, None, Some(duplicate)).await;
    assert_eq!(reason(answer), lost);
    let failure = doc! {"ok": 0, "code": 13_i32, "codeName": "Fixture", "errmsg": "no write"};
    let (answer, _) = end(&application, &claim, None, Some(failure)).await;
    assert!(
        matches!(answer, Err(GuardedWriteError::Mongo(error)) if error.to_string().contains("no write"))
    );
    assert!(application.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_refused_event_ends_the_publication() {
    let mut claim = claim();
    claim.first_command = Some(command().receipt);
    let refused = Application {
        event: Some(|| EventAppendError::Domain(SandboxStoreError::Conflict)),
        ..Application::default()
    };
    let (answer, sent) = end(&refused, &claim, None, None).await;
    assert_eq!(reason(answer), SandboxStoreError::Conflict.to_string());
    assert_eq!(updates(&sent), ["worktrees"]);
    let failed = Application {
        event: Some(|| EventAppendError::Driver(mongodb::error::Error::custom("no event"))),
        ..Application::default()
    };
    let (answer, _) = end(&failed, &claim, None, None).await;
    assert!(matches!(answer, Err(GuardedWriteError::Mongo(_))));
    let kept = Application {
        refuses_command: true,
        ..Application::default()
    };
    let (answer, sent) = end(&kept, &claim, None, None).await;
    assert_eq!(reason(answer), "command");
    assert_eq!(updates(&sent), ["worktrees"]);
}

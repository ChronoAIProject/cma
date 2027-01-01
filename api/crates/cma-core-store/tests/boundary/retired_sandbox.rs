//! A Stop or a final Delete without a runtime receipt holds the Sandbox that proves it.
use super::{
    cold_receiver::native_home,
    mongo_peer::{found, Peer},
    publication_step::worktree,
    retained_decisions::{agent, sandbox},
};
use cma_core_store::{
    agent_admission_errors::ApplyError,
    agent_worker_transaction::retired_sandbox::{rules::*, *},
    work_schema::envelope,
    DOCUMENT_SCHEMA_VERSION,
};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind},
    store::{
        missing_runtime_stop_is_eligible, retiring_sandbox_process_is_absent, AgentWorkMutation,
        SandboxStoreError,
    },
    Agent, AgentEffect, AgentLogKind, AgentStatus, AgentStopReason, AgentWorkReceipt, Sandbox,
    SandboxEventKind, SandboxStatus,
};
use mongodb::bson::{doc, Document};

const AT: &str = "2026-09-05T00:31:00Z";
/// One second before the publication, so its operation is still live.
const ADMITTED_MS: i64 = 1_788_568_259_000;
const GENERATION: u64 = 7;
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

/// An Agent of the last runtime that executes a numbered operation.
fn held(status: AgentStatus, kind: MajorOpKind) -> Agent {
    let mut agent = agent();
    agent.status = status;
    agent.conversation.conversation_id = Some("conversation".into());
    agent.conversation.runtime_generation = Some(GENERATION);
    let operation = "operation".into();
    let lease = ActiveOpLease::successor(None, operation, kind, "worker".into(), ADMITTED_MS);
    agent.hydrate_operation_lease(Some(lease.unwrap()));
    agent
}

/// Publish this Agent without a change of its receipts.
fn publish(current: &Agent, agent: Agent, log: AgentLogKind) -> AgentWorkMutation {
    AgentWorkMutation {
        expected_agent_revision: current.revision,
        holder: "worker".into(),
        fence: current.operation_lease().unwrap().op_fence,
        agent,
        worktree: None,
        appended_at: AT.into(),
        sandbox_event: None,
        agent_logs: vec![log],
    }
}

fn ended(current: &Agent, next: AgentStatus, reason: Option<AgentStopReason>) -> Agent {
    let mut agent = current.clone();
    agent.work.settle(AT.into());
    agent.transition(next, AT.into(), reason).unwrap();
    agent.conversation.last_seq += 1;
    agent
}

pub(super) fn stop(reason: AgentStopReason) -> (Agent, AgentWorkMutation) {
    let mut current = held(AgentStatus::Stopping, MajorOpKind::StopAgent);
    current.requested_stop_reason = Some(reason.clone());
    let log = AgentLogKind::Stopped {
        reason: reason.as_str().into(),
    };
    let next = ended(&current, AgentStatus::Stopped, Some(reason));
    let mut mutation = publish(&current, next, log);
    mutation.sandbox_event = Some(SandboxEventKind::AgentStatusChanged {
        agent_id: current.id.clone(),
        from: AgentStatus::Stopping,
        to: AgentStatus::Stopped,
    });
    (current, mutation)
}

fn delete() -> (Agent, AgentWorkMutation) {
    let current = held(AgentStatus::Deleting, MajorOpKind::DeleteAgent);
    let next = ended(&current, AgentStatus::Deleted, None);
    let mut mutation = publish(&current, next, AgentLogKind::Deleted);
    mutation.sandbox_event = Some(SandboxEventKind::AgentDeleted {
        agent_id: current.id.clone(),
    });
    (current, mutation)
}

pub(super) fn row(status: &str, revision: i64) -> Document {
    doc! {"_id": "sbx_lifecycle", "status": status, "revision": revision}
}

/// The row of the peer carries only the status and the revision.
/// The application decodes its own Sandbox rows.
pub(super) fn read_sandbox(row: &Document) -> Result<Sandbox, SandboxStoreError> {
    let corrupt = |_| SandboxStoreError::Corrupt("sandbox fixture".into());
    let revision = row.get_i64("revision").map_err(corrupt)?;
    let status = row.get_str("status").map_err(corrupt)?;
    let mut sandbox = sandbox();
    sandbox.revision = revision as u64;
    // No key was issued, so none was delivered.
    sandbox.credential.delivered = false;
    if status != "retired" {
        sandbox.retired_at = None;
        sandbox.lifecycle.home = Some(Box::new(native_home(&sandbox.id)));
        sandbox.lifecycle.runtime_generation_high_water = GENERATION;
        sandbox.status = SandboxStatus::Active;
    }
    if status == "retiring" {
        let kind = MajorOpKind::RetireSandbox;
        let lease = ActiveOpLease::successor(None, "retire".into(), kind, "member".into(), 1_000);
        sandbox.status = SandboxStatus::Retiring;
        sandbox.hydrate_operation_lease(lease);
    }
    sandbox.validate().unwrap();
    Ok(sandbox)
}

fn failure() -> Document {
    doc! {"ok": 0, "code": 13_i32, "codeName": "Fixture", "errmsg": "fixture"}
}

struct Attempt {
    answer: Result<(), ApplyError>,
    sent: Vec<Document>,
}

impl Attempt {
    fn refusal(&self) -> &SandboxStoreError {
        match &self.answer {
            Err(ApplyError::Domain(error)) => error,
            other => panic!("{other:?}"),
        }
    }

    fn commands(&self) -> Vec<&str> {
        self.sent
            .iter()
            .map(|command| command.keys().next().unwrap().as_str())
            .collect()
    }
}

/// Fence the Sandbox of this publication. Without rows the read fails.
async fn attempt(
    (current, mutation): &(Agent, AgentWorkMutation),
    missing_runtime_stop: bool,
    rows: Option<Vec<Document>>,
    written: Option<Document>,
) -> Attempt {
    let peer = Peer::start(move |command| {
        if !command.contains_key("find") {
            return written.clone();
        }
        match &rows {
            Some(rows) => found(command, rows.clone()),
            None => Some(failure()),
        }
    })
    .await;
    let mut session = peer.client.start_session().await.unwrap();
    let sandboxes = RetiredSandbox {
        read: read_sandbox,
        missing_runtime_stop,
    };
    let tree = worktree(current, "");
    let work = (current, &tree, current.conversation.last_seq);
    let answer =
        fence_retired_sandbox(&peer.store(), sandboxes, work, mutation, &mut session).await;
    Attempt {
        answer,
        sent: peer.sent(),
    }
}

#[test]
fn a_deleting_agent_ends_deleted() {
    for current in STATUSES {
        for next in STATUSES {
            let step = (current, next) == (AgentStatus::Deleting, AgentStatus::Deleted);
            for numbered in [true, false] {
                assert_eq!(final_delete(numbered, current, next), step && numbered);
            }
        }
    }
}

#[test]
fn a_publication_without_a_receipt_needs_its_sandbox() {
    for bits in 0..8 {
        let [stops, deletes, same] = [1, 2, 4].map(|bit| bits & bit != 0);
        let needed = same && (stops || deletes);
        assert_eq!(needs_sandbox(stops, deletes, same), needed);
    }
    for (kind, from, to) in [
        (
            MajorOpKind::StopAgent,
            AgentStatus::Stopping,
            AgentStatus::Stopped,
        ),
        (
            MajorOpKind::DeleteAgent,
            AgentStatus::Deleting,
            AgentStatus::Deleted,
        ),
    ] {
        for current in STATUSES {
            for next in STATUSES {
                let agent = held(current, kind);
                let mut published = agent.clone();
                published.status = next;
                let mutation = publish(&agent, published, AgentLogKind::Deleted);
                let ends = ends_without_receipt(&agent, &mutation);
                assert_eq!(ends, (current, next) == (from, to), "{current:?} {next:?}");
            }
        }
    }
    for (current, mutation) in [stop(AgentStopReason::Owner), delete()] {
        assert!(ends_without_receipt(&current, &mutation));
        let mut later = mutation.clone();
        later.fence += 1;
        assert!(!ends_without_receipt(&current, &later));
        let mut proved = mutation;
        proved.agent.work.receipts.push(AgentWorkReceipt {
            effect: AgentEffect::CloseProcess,
            operation_id: "close".into(),
            request_sha256: "a".repeat(64),
            completed_at: AT.into(),
        });
        assert!(!ends_without_receipt(&current, &proved));
    }
}

#[tokio::test]
async fn a_proved_absence_holds_the_sandbox_that_was_read() {
    for (work, status) in [
        (stop(AgentStopReason::Owner), "retiring"),
        (delete(), "retired"),
    ] {
        let held = attempt(&work, false, Some(vec![row(status, 7)]), None).await;
        held.answer.as_ref().unwrap();
        assert_eq!(held.commands(), ["find", "update"]);
        let [read, write] = held.sent.as_slice() else {
            panic!("{:?}", held.sent)
        };
        assert_eq!(read.get_str("find").unwrap(), "sandboxes");
        let id = doc! {"_id": "sbx_lifecycle"};
        assert_eq!(read.get_document("filter").unwrap(), &id);
        assert_eq!(write.get_str("update").unwrap(), "sandboxes");
        let update = write.get_array("updates").unwrap()[0]
            .as_document()
            .unwrap();
        let filter = envelope::query(doc! {
            "_id": "sbx_lifecycle",
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "revision": 7_i64,
        });
        assert_eq!(update.get_document("q").unwrap(), &filter);
        let raised = doc! {"$inc": {"runtime_writer_claim_fence": 1_i64}};
        assert_eq!(update.get_document("u").unwrap(), &raised);
        assert_eq!(
            read.get_document("lsid").unwrap(),
            write.get_document("lsid").unwrap()
        );

        // The fixture turns this revision into one above Int64.
        let above = attempt(&work, false, Some(vec![row(status, -1)]), None).await;
        assert!(matches!(above.refusal(), SandboxStoreError::Conflict));
        assert_eq!(above.commands(), ["find"]);
    }
}

#[tokio::test]
async fn a_missing_runtime_needs_the_switch() {
    for bits in 0..16 {
        let [stops, process_absent, runtime_missing, accepted] =
            [1, 2, 4, 8].map(|bit| bits & bit != 0);
        let refused = refuses_missing_runtime(&AbsentRuntime {
            stops,
            process_absent,
            runtime_missing,
            accepted,
        });
        // Only one row of the table is refused.
        assert_eq!(refused, bits == 5, "{bits}");
    }
    let retiring = row("retiring", 7);
    let parent = read_sandbox(&retiring).unwrap();
    // An operator's Stop has no proof in the Sandbox, only a missing runtime.
    for (reason, absent) in [
        (AgentStopReason::Owner, true),
        (AgentStopReason::Operator, false),
    ] {
        let work = stop(reason);
        assert_eq!(retiring_sandbox_process_is_absent(&work.0, &parent), absent);
        assert!(missing_runtime_stop_is_eligible(&work.0, &parent));
        for accepted in [true, false] {
            let held = attempt(&work, accepted, Some(vec![retiring.clone()]), None).await;
            if absent || accepted {
                held.answer.as_ref().unwrap();
                assert_eq!(held.commands(), ["find", "update"]);
            } else {
                assert!(matches!(held.refusal(), SandboxStoreError::Conflict));
                assert_eq!(held.commands(), ["find"]);
            }
        }
    }
}

#[tokio::test]
async fn an_unproved_end_writes_nothing() {
    for (work, status) in [
        (stop(AgentStopReason::Owner), "retiring"),
        (delete(), "retired"),
    ] {
        let missing = attempt(&work, true, Some(vec![]), None).await;
        assert!(matches!(missing.refusal(), SandboxStoreError::NotFound));
        let unreadable = Some(vec![doc! {"_id": "sbx_lifecycle"}]);
        let unreadable = attempt(&work, true, unreadable, None).await;
        assert!(matches!(
            unreadable.refusal(),
            SandboxStoreError::Corrupt(_)
        ));
        // A live Sandbox proves no absence, also with the switch on.
        let live = attempt(&work, true, Some(vec![row("active", 7)]), None).await;
        assert!(matches!(live.refusal(), SandboxStoreError::Conflict));
        let failed = attempt(&work, true, None, None).await;
        assert!(matches!(failed.answer, Err(ApplyError::Driver(_))));
        for refused in [&missing, &unreadable, &live, &failed] {
            assert_eq!(refused.commands(), ["find"]);
        }

        let rows = Some(vec![row(status, 7)]);
        let unmatched = Some(doc! {"ok": 1, "n": 0, "nModified": 0});
        let moved = attempt(&work, true, rows.clone(), unmatched).await;
        assert!(matches!(moved.refusal(), SandboxStoreError::Conflict));
        let unwritten = attempt(&work, true, rows, Some(failure())).await;
        assert!(matches!(unwritten.answer, Err(ApplyError::Driver(_))));
        for refused in [&moved, &unwritten] {
            assert_eq!(refused.commands(), ["find", "update"]);
        }
    }
}

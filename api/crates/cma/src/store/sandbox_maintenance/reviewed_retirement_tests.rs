use super::*;
use crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home;
use crate::store::sandbox_operator_mongo_integration_tests::{agent, database, sandbox, workspace};
use layer2_core::sandbox::store::{AgentLogStore, AgentStore, SandboxStore, WorkspaceStore};
use layer2_core::sandbox::{
    AgentLogKind, AgentStatus, AgentStopReason, AgentWorkLease, QueuedAgentMessage,
};
use layer2_core::SubjectId;

const NOW: &str = "2026-09-19T00:00:00Z";
const CUTOFF: &str = "2026-09-17T00:00:00Z";

fn fixture(id: &str) -> (Sandbox, ReviewedRetirementMember) {
    let mut sandbox = sandbox(id, "test-owner", "reviewed", SandboxStatus::Active, "old");
    let home = native_home(&sandbox.id);
    let runtime = sandbox.runtime.as_mut().unwrap();
    runtime.runtime_id = "agent-sandbox:member:sandbox-uid".into();
    runtime.runtime_version = home
        .native_pool
        .as_ref()
        .unwrap()
        .request
        .pool
        .spec
        .image
        .uri
        .clone();
    let member = ReviewedRetirementMember {
        batch_sha256: "a".repeat(64),
        member_sha256: "b".repeat(64),
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        created_at: sandbox.created_at.clone(),
        revision: sandbox.revision,
        status: sandbox.status,
        last_activity_at: sandbox.last_activity_at.clone(),
        idle_before: CUTOFF.into(),
        runtime: runtime.clone(),
        home: Box::new(home),
    };
    sandbox.lifecycle.home = Some(member.home.clone());
    (sandbox, member)
}

async fn seed(store: &MongoSandboxStore, id: &str) -> (Sandbox, ReviewedRetirementMember) {
    let (sandbox, member) = fixture(id);
    store.create_sandbox(sandbox.clone()).await.unwrap();
    (sandbox, member)
}

#[test]
fn each_stored_fact_of_a_child_row_reaches_the_decision() {
    let (sandbox, _) = fixture("sbx_reviewed_rows");
    let cutoff = seconds_from_rfc3339(CUTOFF).unwrap();
    let child = |status| agent(&sandbox, "agt_reviewed_rows", status);
    let judge = |agents: &[Agent], workspaces: &[Workspace]| {
        let found = judge_rows(&sandbox, agents, workspaces, cutoff);
        (found.agent_holds, found.workspace_holds)
    };
    let quiet = [child(AgentStatus::Failed), child(AgentStatus::Ready)];
    assert_eq!(judge(&[], &[]), (false, false));
    assert_eq!(judge(&quiet, &[workspace(&sandbox)]), (false, false));

    // The flag names a fact that also holds a live Agent's Sandbox.
    let agents: [(fn(&mut Agent), bool); 9] = [
        (|row| row.owner = SubjectId("other-owner".into()), true),
        (|row| row.sandbox_id = SandboxId("sbx_other".into()), true),
        (|row| row.updated_at = CUTOFF.into(), true),
        (|row| row.updated_at = "no time".into(), true),
        (
            |row| row.work.cleanup_not_before = Some(CUTOFF.into()),
            false,
        ),
        (
            |row| {
                row.work.lease = Some(AgentWorkLease {
                    holder: "worker".into(),
                    fence: 1,
                    expires_at: CUTOFF.into(),
                });
            },
            false,
        ),
        (|row| row.conversation.active_turn = Some(1), false),
        (
            |row| {
                let message = QueuedAgentMessage::new(3, "input".into(), CUTOFF.into());
                row.conversation.queued_messages.push(message.unwrap());
            },
            false,
        ),
        (
            |row| row.requested_stop_reason = Some(AgentStopReason::Owner),
            false,
        ),
    ];
    for (position, (change, holds_live)) in agents.into_iter().enumerate() {
        for (status, holds) in [
            (AgentStatus::Failed, true),
            (AgentStatus::Ready, holds_live),
        ] {
            let mut changed = child(status);
            change(&mut changed);
            let rows = [child(AgentStatus::Failed), changed];
            assert_eq!(judge(&rows, &[]), (holds, false), "{position} {status:?}");
        }
    }

    let workspaces: [fn(&mut Workspace, &str); 3] = [
        |row, at| row.created_at = at.into(),
        |row, at| row.ready_at = Some(at.into()),
        |row, at| row.removed_at = Some(at.into()),
    ];
    for (position, change) in workspaces.into_iter().enumerate() {
        for (at, holds) in [
            (CUTOFF, true),
            ("no time", true),
            ("2026-09-16T23:59:59Z", false),
        ] {
            let mut changed = workspace(&sandbox);
            change(&mut changed, at);
            let rows = [workspace(&sandbox), changed];
            assert_eq!(judge(&quiet, &rows), (false, holds), "{position} {at}");
        }
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn each_open_finding_keeps_a_reviewed_sandbox() {
    for case in ["none", "control", "session", "agent", "created", "ready"] {
        let (client, name, store) = database("reviewed_retirement_findings").await;
        let (sandbox, member) = seed(&store, "sbx_reviewed_findings").await;
        let mut child = agent(&sandbox, "agt_reviewed_findings", AgentStatus::Failed);
        let mut space = workspace(&sandbox);
        match case {
            "agent" => child.updated_at = CUTOFF.into(),
            "created" => space.created_at = CUTOFF.into(),
            "ready" => space.ready_at = Some(CUTOFF.into()),
            _ => {}
        }
        store.create_agent(child).await.unwrap();
        store.create_workspace(space).await.unwrap();
        let open = match case {
            "control" => Some(&store.sandbox_controls),
            "session" => Some(&store.sandbox_sessions),
            _ => None,
        };
        if let Some(rows) = open {
            let id = sandbox.id.as_str();
            rows.insert_one(doc! { "_id": "open", "sandbox_id": id, "queued": true })
                .await
                .unwrap();
        }
        if case != "none" {
            let outcome = store.admit_reviewed_retirement(&member, NOW).await.unwrap();
            assert_eq!(outcome, ReviewedRetirementOutcome::NotEligible, "{case}");
            assert_unadmitted(&store, &member, &sandbox).await;
        }
        if let Some(rows) = open {
            rows.delete_one(doc! { "_id": "open" }).await.unwrap();
        }
        if case == "none" || open.is_some() {
            let outcome = store.admit_reviewed_retirement(&member, NOW).await.unwrap();
            assert!(
                matches!(outcome, ReviewedRetirementOutcome::Accepted(_)),
                "{case}: {outcome:?}"
            );
        }
        client.database(&name).drop().await.unwrap();
    }
}

#[test]
#[ignore = "runs the operator CLI wire compatibility check with Python 3"]
fn executor_matches_rust_member_and_receipt_wire_bytes() {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let (_, mut member) = fixture("sbx_receipt_wire");
    member.owner = layer2_core::SubjectId("synthetic-用户".into());
    assert!(member.validate(NOW));
    let receipt = ReviewedRetirementReceipt {
        batch_sha256: member.batch_sha256.clone(),
        member_sha256: member.member_sha256.clone(),
        guard_sha256: member.fingerprint().unwrap(),
        sandbox_id: member.sandbox_id.clone(),
        accepted_revision: member.revision + 1,
        event_sequence: 3,
    };
    let vector = serde_json::to_vec(&(member, receipt)).unwrap();
    let script = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../.github/scripts/sandbox-retirement-receipt-vector.py"
    );
    let mut child = Command::new("python3")
        .args(["-B", script])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let sent = child.stdin.take().unwrap().write_all(&vector);
    let status = child.wait().unwrap();
    sent.unwrap();
    assert!(status.success(), "the executor rejected the Rust receipt");
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn persists_exact_batch_member_receipt_and_retirement_event() {
    let (client, name, store) = database("reviewed_retirement").await;
    let (original, member) = seed(&store, "sbx_reviewed").await;
    let accepted = store.admit_reviewed_retirement(&member, NOW).await.unwrap();
    let ReviewedRetirementOutcome::Accepted(receipt) = &accepted else {
        panic!("unexpected admission: {accepted:?}");
    };
    assert_eq!(receipt.accepted_revision, original.revision + 1);
    let independent = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert_eq!(
        independent
            .reviewed_retirement_receipt(
                &member.sandbox_id,
                &member.batch_sha256,
                &member.member_sha256
            )
            .await
            .unwrap(),
        Some(receipt.clone())
    );
    let events = independent
        .sandbox_events(&member.sandbox_id, 0, 10)
        .await
        .unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].seq, receipt.event_sequence);
    assert_eq!(
        independent
            .admit_reviewed_retirement(&member, NOW)
            .await
            .unwrap(),
        accepted
    );
    let mut altered = member.clone();
    altered.idle_before = "2026-09-16T00:00:00Z".into();
    assert!(altered.validate(NOW));
    assert_eq!(
        independent
            .admit_reviewed_retirement(&altered, NOW)
            .await
            .unwrap(),
        ReviewedRetirementOutcome::NotEligible
    );
    let mut other_batch = member.clone();
    other_batch.batch_sha256 = "c".repeat(64);
    assert_eq!(
        independent
            .admit_reviewed_retirement(&other_batch, NOW)
            .await
            .unwrap(),
        ReviewedRetirementOutcome::ObserveExisting
    );
    assert!(independent
        .reviewed_retirement_receipt(
            &member.sandbox_id,
            &other_batch.batch_sha256,
            &member.member_sha256
        )
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        independent
            .sandbox_events(&member.sandbox_id, 0, 10)
            .await
            .unwrap(),
        events
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn child_publication_between_snapshot_and_retirement_prevents_admission() {
    let (client, name, store) = database("reviewed_retirement_race").await;
    let (original, member) = seed(&store, "sbx_reviewed_race").await;
    let mut child = agent(&original, "agt_reviewed_race", AgentStatus::Failed);
    store.create_agent(child.clone()).await.unwrap();
    let mut session = client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let sources = evidence::capture_activities(&store, &member.sandbox_id, &mut scope)
        .await
        .unwrap();
    let prior = child.revision;
    child.revision += 1;
    child.updated_at = NOW.into();
    store.save_agent(prior, child).await.unwrap();
    let result = scoped::apply_after_snapshot(&store, &member, NOW, &sources, &mut scope).await;
    assert!(matches!(
        result,
        Err(ApplyError::Driver(_)) | Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));
    scope.release().abort_transaction().await.unwrap();
    assert_eq!(
        store.get_sandbox(&member.sandbox_id).await.unwrap(),
        Some(original)
    );
    assert!(store
        .sandbox_events(&member.sandbox_id, 0, 10)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        store.admit_reviewed_retirement(&member, NOW).await.unwrap(),
        ReviewedRetirementOutcome::NotEligible
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn quiet_live_agent_cannot_hide_a_terminal_siblings_queued_command() {
    let (client, name, store) = database("reviewed_retirement_mixed").await;
    let (sandbox, member) = seed(&store, "sbx_reviewed_mixed").await;
    let ready = agent(&sandbox, "agt_reviewed_ready", AgentStatus::Ready);
    let failed = agent(&sandbox, "agt_reviewed_failed", AgentStatus::Failed);
    store.create_agent(ready.clone()).await.unwrap();
    store.create_agent(failed.clone()).await.unwrap();
    store
        .append_agent_log(
            &ready.id,
            ready.created_at.clone(),
            AgentLogKind::ConversationOpened {
                conversation_id: ready.conversation.conversation_id.unwrap(),
                runtime_generation: 1,
            },
        )
        .await
        .unwrap();
    store
        .agent_commands
        .insert_one(doc! {
            "_id": "terminal-queued",
            "document_schema_version": crate::store::sandbox_mongo::DOCUMENT_SCHEMA_VERSION,
            "agent_id": failed.id.as_str(),
            "status": "queued",
        })
        .await
        .unwrap();
    assert_eq!(
        store.admit_reviewed_retirement(&member, NOW).await.unwrap(),
        ReviewedRetirementOutcome::NotEligible
    );
    assert_unadmitted(&store, &member, &sandbox).await;
    store
        .agent_commands
        .delete_one(doc! { "_id": "terminal-queued" })
        .await
        .unwrap();
    let admitted = store.admit_reviewed_retirement(&member, NOW).await.unwrap();
    assert!(
        matches!(admitted, ReviewedRetirementOutcome::Accepted(_)),
        "{admitted:?}"
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn matching_request_and_record_cannot_replace_the_native_home_runtime_uid() {
    let (client, name, store) = database("reviewed_retirement_replacement").await;
    let (original, member) = seed(&store, "sbx_reviewed_replacement").await;
    assert!(member.validate(NOW));
    let mut changed = original.clone();
    changed.revision += 1;
    let replacement = changed.runtime.as_mut().unwrap();
    replacement.runtime_id = "agent-sandbox:member:replacement-uid".into();
    let mut request = member;
    request.revision = changed.revision;
    request.runtime = replacement.clone();
    store
        .save_sandbox(original.revision, changed.clone())
        .await
        .unwrap();
    assert!(request.matches(&changed));
    assert!(!request.validate(NOW));
    assert_eq!(
        store
            .admit_reviewed_retirement(&request, NOW)
            .await
            .unwrap(),
        ReviewedRetirementOutcome::NotEligible
    );
    assert_unadmitted(&store, &request, &changed).await;
    client.database(&name).drop().await.unwrap();
}

async fn assert_unadmitted(
    store: &MongoSandboxStore,
    member: &ReviewedRetirementMember,
    sandbox: &Sandbox,
) {
    assert_eq!(
        store
            .get_sandbox(&member.sandbox_id)
            .await
            .unwrap()
            .as_ref(),
        Some(sandbox)
    );
    assert!(store
        .sandbox_events(&member.sandbox_id, 0, 10)
        .await
        .unwrap()
        .is_empty());
    assert!(store
        .reviewed_retirement_receipt(
            &member.sandbox_id,
            &member.batch_sha256,
            &member.member_sha256
        )
        .await
        .unwrap()
        .is_none());
}

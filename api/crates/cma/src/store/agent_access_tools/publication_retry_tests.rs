//! Real consent/enrollment paths retain typed known-abort evidence, not new authority.
use super::*;
use crate::store::agent_access_requests::{AgentAccessPhase, AgentAccessRecord};
use layer2_core::sandbox::agent_access::AgentAccessError;
use layer2_core::sandbox::agent_access_tool::{AgentAccessProposal, AgentAccessRequester};
use layer2_core::sandbox::agent_io::AgentAuthorizationRevision;
use layer2_core::sandbox::store::AgentStore;
use layer2_core::ServiceId;
#[path = "publication_retry_tests/fixture.rs"]
mod fixture;
#[path = "publication_retry_tests/maintenance.rs"]
mod maintenance;
#[path = "publication_retry_tests/owner_scope.rs"]
mod owner_scope;
use fixture::{assert_starts, Fixture};

fn proposal() -> AgentAccessProposal {
    AgentAccessProposal {
        request_key: "retry-proof".into(),
        retry_of: None,
        services: vec!["github".into()],
        reason: "Read the approved repository".into(),
    }
}

async fn consent_lineage_abort_retries_exact_owner_save_and_proposal_once_case(owner_save: bool) {
    let f = Fixture::new(true).await;
    f.abort("aggregate", Some("agents"), 1);
    let result = if owner_save {
        f.owner_save(f.original_services(), "owner-key").await
    } else {
        f.store
            .request_agent_access(f.requester(), proposal())
            .await
    };
    let (fired, commands) = f.clear().await;
    let count = f
        .independent
        .agent_access_requests
        .count_documents(doc! {})
        .await
        .unwrap();
    let replay = if owner_save {
        f.owner_save(f.original_services(), "owner-key").await
    } else {
        f.store
            .request_agent_access(f.requester(), proposal())
            .await
    };
    let mut changed = proposal();
    changed.reason = "Different request".into();
    let mismatch = if owner_save {
        f.owner_save(vec![ServiceId::new("new-scope")], "owner-key")
            .await
    } else {
        f.store.request_agent_access(f.requester(), changed).await
    };
    f.cleanup().await;
    assert!(fired);
    let record = result.expect("known-aborted consent lineage read must retry");
    assert_starts(&commands, 2);
    assert_eq!(count, 1);
    assert_eq!(replay.unwrap(), record);
    assert_eq!(mismatch, Err(AgentAccessError::Conflict));
    assert_eq!(record.revision, 1);
    assert_eq!(
        record.phase,
        if owner_save {
            AgentAccessPhase::Connecting
        } else {
            AgentAccessPhase::Pending
        }
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn consent_start_fence_abort_retries_with_original_work_claim() {
    let f = Fixture::new(true).await;
    f.abort("update", Some("sandboxes"), 1);
    let result = f
        .with_work(f.owner_save(f.original_services(), "start-fence"))
        .await;
    let (fired, commands) = f.clear().await;
    let count = f
        .independent
        .agent_access_requests
        .count_documents(doc! {})
        .await
        .unwrap();
    f.cleanup().await;
    assert!(fired);
    result.expect("known-aborted start fence must enter the consent retry loop");
    assert_starts(&commands, 2);
    assert_eq!(count, 1);
}

async fn consent_abort_bound_and_stale_scope_never_publish_a_new_authority_case(persistent: bool) {
    let f = Fixture::new(true).await;
    f.abort("aggregate", Some("agents"), if persistent { 5 } else { 1 });
    let result = f
        .owner_save(
            if persistent {
                f.original_services()
            } else {
                vec![ServiceId::new("stale")]
            },
            "guard",
        )
        .await;
    let (fired, commands) = f.clear().await;
    let count = f
        .independent
        .agent_access_requests
        .count_documents(doc! {})
        .await
        .unwrap();
    f.cleanup().await;
    assert!(fired);
    assert_eq!(
        result,
        Err(if persistent {
            AgentAccessError::Unavailable
        } else {
            AgentAccessError::Conflict
        })
    );
    assert_starts(&commands, if persistent { 5 } else { 2 });
    assert_eq!(count, 0);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn consent_unknown_commit_returns_unavailable_without_mutation_replay() {
    let f = Fixture::new(true).await;
    f.arm("commitTransaction", None, 5, doc! {"writeConcernError":{"code":50_i32,"codeName":"MaxTimeMSExpired","errmsg":"uncertain consent commit"}});
    let result = f
        .owner_save(f.original_services(), "unknown-owner-key")
        .await;
    let (fired, commands) = f.clear().await;
    let mut read_session = f.committed_read_session(&commands).await;
    let record = f
        .independent
        .agent_access_requests
        .find_one(doc! {})
        .max_time(std::time::Duration::from_secs(5))
        .session(&mut read_session)
        .await
        .unwrap();
    let count = f
        .independent
        .agent_access_requests
        .count_documents(doc! {})
        .max_time(std::time::Duration::from_secs(5))
        .session(&mut read_session)
        .await
        .unwrap();
    let replay = f
        .owner_save(f.original_services(), "unknown-owner-key")
        .await;
    f.cleanup().await;
    assert!(fired);
    assert_eq!(result, Err(AgentAccessError::Unavailable));
    assert_starts(&commands, 1);
    assert_eq!(count, 1);
    let replay = replay.unwrap();
    assert_eq!(replay.revision, 1);
    assert_eq!(record.unwrap().get_str("_id").unwrap(), replay.id.as_str());
}

async fn prepared_tool_receipt_abort_retries_original_resolve_and_confirm_case(confirm: bool) {
    let f = Fixture::new(false).await;
    let before = f
        .independent
        .get_agent(&f.state.creation.as_ref().unwrap().agent_id)
        .await
        .unwrap();
    let original = if confirm {
        Some(
            f.source
                .resolve(&f.runtime, &f.open, f.open_fence())
                .await
                .unwrap()
                .unwrap(),
        )
    } else {
        None
    };
    f.abort("find", Some("native_prepared_sandboxes"), 1);
    let result = if let Some(binding) = &original {
        f.source
            .confirm_open(binding, "prepared-session")
            .await
            .map(|()| binding.clone())
    } else {
        f.source
            .resolve(&f.runtime, &f.open, f.open_fence())
            .await
            .map(Option::unwrap)
    };
    let (fired, commands) = f.clear().await;
    let count = f
        .independent
        .agent_access_tools
        .count_documents(doc! {})
        .await
        .unwrap();
    let after = f
        .independent
        .get_agent(&f.state.creation.as_ref().unwrap().agent_id)
        .await
        .unwrap();
    f.cleanup().await;
    assert!(fired);
    let binding =
        result.expect("prepared receipt Driver abort must not become authority rejection");
    assert_starts(&commands, 2);
    assert_eq!(count, 1);
    assert_eq!(before, after);
    assert_eq!(binding.scope().0, &f.runtime);
    if let Some(original) = original {
        assert_eq!(binding, original);
    }
}

async fn tool_start_abort_bound_and_prepared_identity_refusal_preserve_enrollment_case(
    failures: i32,
) {
    let f = Fixture::new(false).await;
    let budget = std::time::Duration::from_millis(600);
    let source = if failures == 1 {
        f.source.clone()
    } else {
        MongoAgentAccessToolSource::new(
            f.store.clone(),
            "https://control.example.test",
            &crate::store::agent_access_tools::tests::key(9),
        )
        .unwrap()
        .with_operation_deadline(budget)
    };
    f.abort(
        "update",
        Some("sandboxes"),
        if failures == 1 { 1 } else { 10_000 },
    );
    let (result, elapsed) = f
        .with_work(async {
            let started = tokio::time::Instant::now();
            let result = source.resolve(&f.runtime, &f.open, f.open_fence()).await;
            (result, started.elapsed())
        })
        .await;
    let (fired, commands) = f.clear().await;
    let count = f
        .independent
        .agent_access_tools
        .count_documents(doc! {})
        .await
        .unwrap();
    f.cleanup().await;
    assert!(fired);
    if failures == 1 {
        assert_starts(&commands, 2);
        assert!(result.unwrap().is_some());
        assert_eq!(count, 1);
    } else {
        let starts = commands
            .iter()
            .filter(|command| command.get_bool("startTransaction").ok() == Some(true))
            .count();
        assert!(
            starts >= 2,
            "persistent transient aborts must retry within the original absolute deadline"
        );
        assert_starts(&commands, starts);
        let tolerance = std::time::Duration::from_millis(1_500);
        assert!(
            elapsed <= budget + tolerance,
            "persistent transient aborts must return within deadline plus scheduling tolerance: elapsed={elapsed:?}"
        );
        assert!(matches!(result, Err(AdapterError::Unavailable(_))));
        assert_eq!(count, 0);
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn prepared_tool_wrong_conversation_refuses_after_abort_without_changing_receipt() {
    let f = Fixture::new(false).await;
    let binding = f
        .source
        .resolve(&f.runtime, &f.open, f.open_fence())
        .await
        .unwrap()
        .unwrap();
    let before = f
        .independent
        .agent_access_tools
        .find_one(doc! {})
        .await
        .unwrap();
    f.abort("find", Some("native_prepared_sandboxes"), 1);
    let result = f.source.confirm_open(&binding, "different-session").await;
    let (fired, commands) = f.clear().await;
    let after = f
        .independent
        .agent_access_tools
        .find_one(doc! {})
        .await
        .unwrap();
    f.cleanup().await;
    assert!(fired);
    assert_starts(&commands, 2);
    assert!(matches!(result, Err(AdapterError::Rejected(_))));
    assert_eq!(before, after);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn tool_unknown_commit_returns_without_second_enrollment_transaction() {
    let f = Fixture::new(false).await;
    f.arm("commitTransaction", None, 5, doc! {"writeConcernError":{"code":50_i32,"codeName":"MaxTimeMSExpired","errmsg":"uncertain tool commit"}});
    let result = f.source.resolve(&f.runtime, &f.open, f.open_fence()).await;
    let (fired, commands) = f.clear().await;
    let mut read_session = f.committed_read_session(&commands).await;
    let before = f
        .independent
        .agent_access_tools
        .find_one(doc! {})
        .max_time(std::time::Duration::from_secs(5))
        .session(&mut read_session)
        .await
        .unwrap();
    let replay = f.source.resolve(&f.runtime, &f.open, f.open_fence()).await;
    let after = f
        .independent
        .agent_access_tools
        .find_one(doc! {})
        .max_time(std::time::Duration::from_secs(5))
        .session(&mut read_session)
        .await
        .unwrap();
    let count = f
        .independent
        .agent_access_tools
        .count_documents(doc! {})
        .max_time(std::time::Duration::from_secs(5))
        .session(&mut read_session)
        .await
        .unwrap();
    f.cleanup().await;
    assert!(fired);
    let resolved = result
        .expect("unknown commit with exact durable OpenRecord must resolve without replay")
        .expect("managed enrollment must return its binding");
    assert_starts(&commands, 1);
    assert_eq!(replay.unwrap().unwrap(), resolved);
    assert_eq!(count, 1);
    assert_eq!(before, after);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn tool_unknown_commit_missing_receipt_returns_unavailable_without_second_transaction() {
    let f = Fixture::new(false).await;
    let budget = std::time::Duration::from_millis(350);
    let source = MongoAgentAccessToolSource::new(
        f.store.clone(),
        "https://control.example.test",
        &crate::store::agent_access_tools::tests::key(9),
    )
    .unwrap()
    .with_operation_deadline(budget);
    f.arm(
        "commitTransaction",
        None,
        5,
        doc! {"errorCode": 50_i32, "errorLabels": ["UnknownTransactionCommitResult"]},
    );
    let started = tokio::time::Instant::now();
    let result = source.resolve(&f.runtime, &f.open, f.open_fence()).await;
    let elapsed = started.elapsed();
    let (fired, commands) = f.clear().await;
    let count = f
        .independent
        .agent_access_tools
        .count_documents(doc! {})
        .await
        .unwrap();
    f.cleanup().await;
    assert!(fired);
    assert!(matches!(result, Err(AdapterError::Unavailable(_))));
    assert_starts(&commands, 1);
    assert_eq!(count, 0);
    assert!(
        elapsed <= budget + std::time::Duration::from_millis(1_500),
        "unknown-commit missing receipt reconciliation must stay bounded: elapsed={elapsed:?}"
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn tool_unknown_commit_mismatched_receipt_returns_unavailable_without_second_transaction() {
    let f = Fixture::new(false).await;
    let binding = f
        .source
        .resolve(&f.runtime, &f.open, f.open_fence())
        .await
        .unwrap()
        .unwrap();
    let before = f
        .independent
        .agent_access_tools
        .find_one(doc! {})
        .await
        .unwrap();
    let budget = std::time::Duration::from_millis(350);
    let source = MongoAgentAccessToolSource::new(
        f.store.clone(),
        "https://control.example.test",
        &crate::store::agent_access_tools::tests::key(9),
    )
    .unwrap()
    .with_operation_deadline(budget);
    f.arm(
        "commitTransaction",
        None,
        5,
        doc! {"errorCode": 50_i32, "errorLabels": ["UnknownTransactionCommitResult"]},
    );
    let started = tokio::time::Instant::now();
    let result = source.confirm_open(&binding, "uncommitted-session").await;
    let elapsed = started.elapsed();
    let (fired, commands) = f.clear().await;
    let after = f
        .independent
        .agent_access_tools
        .find_one(doc! {})
        .await
        .unwrap();
    f.cleanup().await;
    assert!(fired);
    assert!(matches!(result, Err(AdapterError::Unavailable(_))));
    assert_starts(&commands, 1);
    assert_eq!(before, after);
    assert!(
        elapsed <= budget + std::time::Duration::from_millis(1_500),
        "unknown-commit mismatched receipt reconciliation must stay bounded: elapsed={elapsed:?}"
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn tool_delayed_body_releases_parent_lock_within_original_deadline() {
    let f = Fixture::new(false).await;
    let budget = std::time::Duration::from_millis(250);
    let source = MongoAgentAccessToolSource::new(
        f.store.clone(),
        "https://control.example.test",
        &crate::store::agent_access_tools::tests::key(9),
    )
    .unwrap()
    .with_operation_deadline(budget);
    let parent_id = f.state.resource.lineage.sandbox.id.clone();
    f.arm(
        "update",
        Some("agent_access_tools"),
        1,
        doc! {"blockConnection": true, "blockTimeMS": 1_500_i32},
    );
    let started = tokio::time::Instant::now();
    let result = source.resolve(&f.runtime, &f.open, f.open_fence()).await;
    let elapsed = started.elapsed();
    let parent_released = f
        .store
        .agent_writes
        .lock_sandbox_until(
            &parent_id,
            tokio::time::Instant::now() + std::time::Duration::from_millis(50),
        )
        .await
        .is_some();
    let (fired, commands) = f.clear().await;
    f.cleanup().await;
    assert!(fired);
    assert!(matches!(result, Err(AdapterError::Unavailable(_))));
    assert!(
        elapsed < std::time::Duration::from_millis(1_200),
        "delayed transaction body must time out within original deadline: elapsed={elapsed:?}"
    );
    assert!(
        parent_released,
        "parent Sandbox lock must be released promptly when transaction body times out"
    );
    assert_starts(&commands, 1);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn tool_delayed_commit_releases_parent_lock_without_second_transaction() {
    let f = Fixture::new(false).await;
    let budget = std::time::Duration::from_millis(250);
    let source = MongoAgentAccessToolSource::new(
        f.store.clone(),
        "https://control.example.test",
        &crate::store::agent_access_tools::tests::key(9),
    )
    .unwrap()
    .with_operation_deadline(budget);
    let parent_id = f.state.resource.lineage.sandbox.id.clone();
    f.arm(
        "commitTransaction",
        None,
        1,
        doc! {"blockConnection": true, "blockTimeMS": 1_500_i32},
    );
    let started = tokio::time::Instant::now();
    let result = source.resolve(&f.runtime, &f.open, f.open_fence()).await;
    let elapsed = started.elapsed();
    let parent_released = f
        .store
        .agent_writes
        .lock_sandbox_until(
            &parent_id,
            tokio::time::Instant::now() + std::time::Duration::from_millis(50),
        )
        .await
        .is_some();
    let (fired, commands) = f.clear().await;
    f.cleanup().await;
    assert!(fired);
    assert!(matches!(result, Err(AdapterError::Unavailable(_))));
    assert!(
        elapsed < std::time::Duration::from_millis(1_200),
        "delayed commit must time out within original deadline: elapsed={elapsed:?}"
    );
    assert!(
        parent_released,
        "parent Sandbox lock must be released promptly when commit times out"
    );
    assert_starts(&commands, 1);
}

async fn admit_sibling_agent(f: &Fixture, suffix: &str) -> (AgentId, AgentOpenRequest) {
    let workspace = f.state.resource.lineage.workspace.clone().unwrap();
    f.independent
        .admit_agent(fixtures::admission(&workspace, suffix))
        .await
        .unwrap();
    let id = AgentId(format!("agt_admission_{suffix}"));
    let mut sibling = f.independent.get_agent(&id).await.unwrap().unwrap();
    let lease = crate::store::agent_access_tools::tests::startup_lease(&sibling, "access-worker");
    sibling.hydrate_operation_lease(Some(lease));
    let expected_revision = sibling.revision;
    sibling.revision += 1;
    f.independent
        .save_agent(expected_revision, sibling.clone())
        .await
        .unwrap();
    crate::store::agent_access_tools::tests::write_open_fence(&f.independent, &sibling).await;
    let state = f.independent.agent_provenance_snapshot(&id).await.unwrap();
    let open = crate::store::agent_access_tools::tests::request(&state);
    (id, open)
}

fn assert_single_quarantined_kill(commands: &[Document], terminal_command: &str) {
    let (terminal_idx, terminal) = commands
        .iter()
        .enumerate()
        .find(|(_, command)| command.contains_key(terminal_command))
        .unwrap_or_else(|| panic!("expected timed-out {terminal_command} command"));
    let timed_out_lsid = terminal
        .get_document("lsid")
        .expect("timed-out terminal command must record its lsid")
        .clone();
    let kills: Vec<(usize, &Document)> = commands
        .iter()
        .enumerate()
        .filter(|(_, command)| {
            command
                .get_array("killSessions")
                .ok()
                .is_some_and(|sessions| {
                    sessions
                        .iter()
                        .any(|entry| entry.as_document() == Some(&timed_out_lsid))
                })
        })
        .collect();
    assert_eq!(
        kills.len(),
        1,
        "timed-out {terminal_command} must schedule strictly one killSessions for its lsid"
    );
    let (kill_idx, kill_cmd) = kills[0];
    assert!(
        kill_idx > terminal_idx,
        "killSessions must run after the timed-out {terminal_command}"
    );
    assert_ne!(
        kill_cmd.get_document("lsid").ok(),
        Some(&timed_out_lsid),
        "killSessions itself must not reuse the quarantined lsid"
    );
    assert!(
        commands[terminal_idx + 1..=kill_idx]
            .iter()
            .all(|command| command.get_document("lsid").ok() != Some(&timed_out_lsid)),
        "quarantined session lsid must not be reused by any command before killSessions settles"
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn tool_delayed_commit_quarantines_session_with_single_kill_for_sibling() {
    let f = Fixture::new(false).await;
    let (sibling_id, sibling_open) = admit_sibling_agent(&f, "delayed_commit_sib").await;
    let primary_id = f.state.creation.as_ref().unwrap().agent_id.clone();
    let budget = std::time::Duration::from_millis(200);
    let source = MongoAgentAccessToolSource::new(
        f.store.clone(),
        "https://control.example.test",
        &crate::store::agent_access_tools::tests::key(9),
    )
    .unwrap()
    .with_operation_deadline(budget);
    let parent_id = f.state.resource.lineage.sandbox.id.clone();
    f.arm(
        "commitTransaction",
        None,
        1,
        doc! {"blockConnection": true, "blockTimeMS": 800_i32, "errorCode": 50_i32},
    );
    let (timed_out, elapsed, parent_released, sibling_result) =
        crate::store::transaction_terminal::join_cleanup(async {
            let started = tokio::time::Instant::now();
            let timed_out = source.resolve(&f.runtime, &f.open, f.open_fence()).await;
            let elapsed = started.elapsed();
            let parent_released = f
                .store
                .agent_writes
                .lock_sandbox_until(
                    &parent_id,
                    tokio::time::Instant::now() + std::time::Duration::from_millis(50),
                )
                .await
                .is_some();
            // Immediately run a sibling Agent enrollment on the same store/client
            // while the single background killSessions is in flight.
            let sibling_result = f.source.resolve(&f.runtime, &sibling_open, 1).await;
            (timed_out, elapsed, parent_released, sibling_result)
        })
        .await;
    let (fired, commands) = f.clear().await;
    let primary_count = f
        .independent
        .agent_access_tools
        .count_documents(doc! {"agent_id": primary_id.as_str()})
        .await
        .unwrap();
    let sibling_count = f
        .independent
        .agent_access_tools
        .count_documents(doc! {"agent_id": sibling_id.as_str()})
        .await
        .unwrap();
    f.cleanup().await;
    assert!(fired);
    assert!(
        matches!(timed_out, Err(AdapterError::Unavailable(_))),
        "timed-out commit must stay indeterminate pending exact receipt"
    );
    assert!(
        elapsed < std::time::Duration::from_millis(1_000),
        "delayed commit must return within original deadline: elapsed={elapsed:?}"
    );
    assert!(
        parent_released,
        "parent Sandbox lock must be released within original deadline"
    );
    assert!(
        sibling_result
            .expect("sibling operation must succeed unaffected by background killSessions")
            .is_some(),
        "sibling Agent must enroll cleanly"
    );
    assert_single_quarantined_kill(&commands, "commitTransaction");
    let primary_writes = commands
        .iter()
        .filter(|command| command.get_str("update").ok() == Some("agent_access_tools"))
        .filter(|command| {
            command.get_array("updates").ok().is_some_and(|updates| {
                updates.iter().any(|entry| {
                    entry
                        .as_document()
                        .and_then(|update| update.get_document("u").ok())
                        .and_then(|doc| doc.get_str("agent_id").ok())
                        == Some(primary_id.as_str())
                })
            })
        })
        .count();
    assert_eq!(
        primary_writes, 1,
        "timed-out commit must never start a second enrollment write"
    );
    assert_eq!(primary_count, 0);
    assert_eq!(sibling_count, 1);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn tool_delayed_abort_quarantines_session_with_single_kill_for_sibling() {
    let f = Fixture::new(false).await;
    let (sibling_id, sibling_open) = admit_sibling_agent(&f, "delayed_abort_sib").await;
    let primary_id = f.state.creation.as_ref().unwrap().agent_id.clone();
    let binding = f
        .source
        .resolve(&f.runtime, &f.open, f.open_fence())
        .await
        .unwrap()
        .unwrap();
    let before = f
        .independent
        .agent_access_tools
        .find_one(doc! {"agent_id": primary_id.as_str()})
        .await
        .unwrap();
    let budget = std::time::Duration::from_millis(200);
    let source = MongoAgentAccessToolSource::new(
        f.store.clone(),
        "https://control.example.test",
        &crate::store::agent_access_tools::tests::key(9),
    )
    .unwrap()
    .with_operation_deadline(budget);
    let parent_id = f.state.resource.lineage.sandbox.id.clone();
    f.arm(
        "abortTransaction",
        None,
        1,
        doc! {"blockConnection": true, "blockTimeMS": 800_i32, "errorCode": 2_i32},
    );
    let (timed_out, elapsed, parent_released, sibling_result) =
        crate::store::transaction_terminal::join_cleanup(async {
            let started = tokio::time::Instant::now();
            let timed_out = source.confirm_open(&binding, "different-session").await;
            let elapsed = started.elapsed();
            let parent_released = f
                .store
                .agent_writes
                .lock_sandbox_until(
                    &parent_id,
                    tokio::time::Instant::now() + std::time::Duration::from_millis(50),
                )
                .await
                .is_some();
            // Immediately run a sibling Agent enrollment on the same store/client
            // while the single background killSessions is in flight.
            let sibling_result = f.source.resolve(&f.runtime, &sibling_open, 1).await;
            (timed_out, elapsed, parent_released, sibling_result)
        })
        .await;
    let (fired, commands) = f.clear().await;
    let after = f
        .independent
        .agent_access_tools
        .find_one(doc! {"agent_id": primary_id.as_str()})
        .await
        .unwrap();
    let sibling_count = f
        .independent
        .agent_access_tools
        .count_documents(doc! {"agent_id": sibling_id.as_str()})
        .await
        .unwrap();
    f.cleanup().await;
    assert!(fired);
    assert!(
        matches!(timed_out, Err(AdapterError::Rejected(_))),
        "wrong conversation must still return rejection after delayed abort times out"
    );
    assert!(
        elapsed < std::time::Duration::from_millis(1_000),
        "delayed abort must return within original deadline: elapsed={elapsed:?}"
    );
    assert!(
        parent_released,
        "parent Sandbox lock must be released within original deadline"
    );
    assert!(
        sibling_result
            .expect("sibling operation must succeed unaffected by background killSessions")
            .is_some(),
        "sibling Agent must enroll cleanly"
    );
    assert_single_quarantined_kill(&commands, "abortTransaction");
    assert_eq!(before, after);
    assert_eq!(sibling_count, 1);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn tool_delayed_kill_beyond_cleanup_timeout_retires_lsid_so_sibling_succeeds() {
    use crate::store::transaction_terminal::{join_cleanup, QuarantineCapacity};
    use std::time::Duration;

    let f = Fixture::new(false).await;
    let quarantine = Arc::new(QuarantineCapacity::for_test(4, Duration::from_millis(150)));
    let store = Arc::new(
        (*f.store)
            .clone()
            .with_transaction_quarantine(Arc::clone(&quarantine)),
    );
    let sibling_source = MongoAgentAccessToolSource::new(
        store.clone(),
        "https://control.example.test",
        &crate::store::agent_access_tools::tests::key(9),
    )
    .unwrap();
    let short_source = MongoAgentAccessToolSource::new(
        store.clone(),
        "https://control.example.test",
        &crate::store::agent_access_tools::tests::key(9),
    )
    .unwrap()
    .with_operation_deadline(Duration::from_millis(150));

    let (sibling_id, sibling_open) = admit_sibling_agent(&f, "delayed_kill_retire_sib").await;
    let primary_id = f.state.creation.as_ref().unwrap().agent_id.clone();
    let binding = sibling_source
        .resolve(&f.runtime, &f.open, f.open_fence())
        .await
        .unwrap()
        .unwrap();
    let before = f
        .independent
        .agent_access_tools
        .find_one(doc! {"agent_id": primary_id.as_str()})
        .await
        .unwrap();

    // Delay both abortTransaction (forcing timeout -> quarantine) and the
    // single killSessions command (800ms > 150ms cleanup timeout) without an
    // error code so MongoDB executes the delayed kill after cleanup times out.
    f.configure_fail_commands(
        &["abortTransaction", "killSessions"],
        2,
        doc! {"blockConnection": true, "blockTimeMS": 800_i32},
    )
    .await;

    let timed_out = join_cleanup(async {
        short_source
            .confirm_open(&binding, "different-session")
            .await
    })
    .await;

    // Cleanup timed out at 150ms while the 800ms killSessions is still delayed
    // on MongoDB; the timed-out session must be retired rather than returned.
    assert!(matches!(timed_out, Err(AdapterError::Rejected(_))));
    assert_eq!(quarantine.active_cleanup_tasks(), 0);
    assert_eq!(quarantine.retired_sessions(), 1);
    assert_eq!(quarantine.retained_sessions(), 1);

    // Start a sibling operation on the SAME client before the delayed kill
    // finishes, then allow the delayed kill to finish and confirm the sibling.
    let sibling_binding = sibling_source
        .resolve(&f.runtime, &sibling_open, 1)
        .await
        .expect("sibling resolve must succeed on a different lsid")
        .expect("sibling enrollment returns binding");
    tokio::time::sleep(Duration::from_millis(900)).await;
    sibling_source
        .confirm_open(&sibling_binding, "sibling-session")
        .await
        .expect("sibling confirmation must succeed after delayed kill finishes");

    let (fired, commands) = f.clear().await;
    let after = f
        .independent
        .agent_access_tools
        .find_one(doc! {"agent_id": primary_id.as_str()})
        .await
        .unwrap();
    let sibling_count = f
        .independent
        .agent_access_tools
        .count_documents(doc! {"agent_id": sibling_id.as_str()})
        .await
        .unwrap();
    f.cleanup().await;

    assert!(fired);
    assert_single_quarantined_kill(&commands, "abortTransaction");
    let (terminal_idx, terminal) = commands
        .iter()
        .enumerate()
        .find(|(_, command)| command.contains_key("abortTransaction"))
        .expect("timed-out abortTransaction command");
    let timed_out_lsid = terminal.get_document("lsid").unwrap();
    assert!(
        commands[terminal_idx + 1..]
            .iter()
            .all(|command| command.get_document("lsid").ok() != Some(timed_out_lsid)),
        "timed-out killSessions must retire lsid from all subsequent sibling reuse"
    );
    assert!(
        commands[terminal_idx + 1..].iter().any(|command| {
            command.get_str("update").ok() == Some("agent_access_tools")
                && command.get_document("lsid").ok() != Some(timed_out_lsid)
        }),
        "sibling operation must execute on a different lsid"
    );
    assert_eq!(quarantine.retired_sessions(), 1);
    assert_eq!(before, after);
    assert_eq!(sibling_count, 1);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn tool_quarantine_capacity_bounds_sessions_releases_parent_lock_and_recovers() {
    use crate::store::transaction_terminal::{join_cleanup, QuarantineCapacity};
    use std::time::Duration;

    const CAPACITY: usize = 2;
    let f = Fixture::new(false).await;
    let quarantine = Arc::new(QuarantineCapacity::for_test(
        CAPACITY,
        Duration::from_secs(10),
    ));
    let store = Arc::new(
        (*f.store)
            .clone()
            .with_transaction_quarantine(Arc::clone(&quarantine)),
    );
    let healthy_source = MongoAgentAccessToolSource::new(
        store.clone(),
        "https://control.example.test",
        &crate::store::agent_access_tools::tests::key(9),
    )
    .unwrap();
    let short_source = MongoAgentAccessToolSource::new(
        store.clone(),
        "https://control.example.test",
        &crate::store::agent_access_tools::tests::key(9),
    )
    .unwrap()
    .with_operation_deadline(Duration::from_millis(150));
    let parent_id = f.state.resource.lineage.sandbox.id.clone();

    let mut siblings = Vec::with_capacity(6);
    for index in 0..6 {
        siblings.push(admit_sibling_agent(&f, &format!("qcap_{index}")).await);
    }
    let binding_0 = healthy_source
        .resolve(&f.runtime, &siblings[0].1, 1)
        .await
        .unwrap()
        .unwrap();
    healthy_source
        .confirm_open(&binding_0, "confirmed-0")
        .await
        .unwrap();
    let binding_1 = healthy_source
        .resolve(&f.runtime, &siblings[1].1, 1)
        .await
        .unwrap()
        .unwrap();
    healthy_source
        .confirm_open(&binding_1, "confirmed-1")
        .await
        .unwrap();

    // Stall 2 abortTransaction + 2 killSessions commands for 1.2s so both
    // quarantine cleanup slots remain occupied while excess callers arrive.
    f.configure_fail_commands(
        &["abortTransaction", "killSessions"],
        4,
        doc! {"blockConnection": true, "blockTimeMS": 1_200_i32},
    )
    .await;

    let (burst_results, burst_elapsed, parent_released) = join_cleanup(async {
        let first = short_source.confirm_open(&binding_0, "wrong-0").await;
        assert!(matches!(first, Err(AdapterError::Rejected(_))));
        let second = short_source.confirm_open(&binding_1, "wrong-1").await;
        assert!(matches!(second, Err(AdapterError::Rejected(_))));
        assert_eq!(quarantine.retained_sessions(), CAPACITY);
        assert_eq!(quarantine.active_cleanup_tasks(), CAPACITY);
        assert_eq!(quarantine.available_slots(), 0);

        let started = tokio::time::Instant::now();
        let results = futures_util::future::join_all(
            siblings[2..6]
                .iter()
                .map(|(_, open)| short_source.resolve(&f.runtime, open, 1)),
        )
        .await;
        let elapsed = started.elapsed();
        assert_eq!(quarantine.peak_retained_sessions(), CAPACITY);
        assert_eq!(quarantine.peak_cleanup_tasks(), CAPACITY);
        let parent_released = store
            .agent_writes
            .lock_sandbox_until(
                &parent_id,
                tokio::time::Instant::now() + Duration::from_millis(50),
            )
            .await
            .is_some();
        (results, elapsed, parent_released)
    })
    .await;

    let (fired, _commands) = f.clear().await;
    assert!(fired);
    assert!(
        burst_results
            .iter()
            .all(|result| matches!(result, Err(AdapterError::Unavailable(_)))),
        "excess callers must fail with Unavailable while cleanup capacity is saturated"
    );
    assert!(
        burst_elapsed < Duration::from_millis(1_000),
        "excess callers must fail within their original deadline: elapsed={burst_elapsed:?}"
    );
    assert!(
        parent_released,
        "parent Sandbox lock must be released promptly while cleanup capacity is saturated"
    );
    assert_eq!(quarantine.retained_sessions(), 0);
    assert_eq!(quarantine.active_cleanup_tasks(), 0);
    assert_eq!(quarantine.available_slots(), CAPACITY);
    assert_eq!(quarantine.peak_retained_sessions(), CAPACITY);
    assert_eq!(quarantine.peak_cleanup_tasks(), CAPACITY);

    // Once the stalled kills complete, cleanup capacity recovers and a
    // subsequent enrollment succeeds cleanly.
    let recovered = healthy_source
        .resolve(&f.runtime, &siblings[2].1, 1)
        .await
        .expect("cleanup capacity must recover after stalled kills complete");
    assert!(recovered.is_some());
    let enrolled_count = f
        .independent
        .agent_access_tools
        .count_documents(doc! {"agent_id": siblings[2].0.as_str()})
        .await
        .unwrap();
    let skipped_count = f
        .independent
        .agent_access_tools
        .count_documents(doc! {"agent_id": {"$in": [
            siblings[3].0.as_str(),
            siblings[4].0.as_str(),
            siblings[5].0.as_str(),
        ]}})
        .await
        .unwrap();
    f.cleanup().await;
    assert_eq!(enrolled_count, 1);
    assert_eq!(skipped_count, 0);
}

async fn uncertain_duplicate_error_never_authorizes_consent_or_prepared_tool_retry_case(
    consent: bool,
) {
    let f = Fixture::new(consent).await;
    f.arm(if consent {"aggregate"} else {"find"},
            Some(if consent {"agents"} else {"native_prepared_sandboxes"}), 1,
            doc! {"errorCode":11000_i32,"errorLabels":["TransientTransactionError","UnknownTransactionCommitResult"]});
    let unavailable = if consent {
        matches!(
            f.owner_save(f.original_services(), "uncertain-label").await,
            Err(AgentAccessError::Unavailable)
        )
    } else {
        matches!(
            f.source.resolve(&f.runtime, &f.open, f.open_fence()).await,
            Err(AdapterError::Unavailable(_))
        )
    };
    let (fired, commands) = f.clear().await;
    let requests = f
        .independent
        .agent_access_requests
        .count_documents(doc! {})
        .await
        .unwrap();
    let tools = f
        .independent
        .agent_access_tools
        .count_documents(doc! {})
        .await
        .unwrap();
    f.cleanup().await;
    assert!(fired);
    assert!(
        unavailable,
        "uncertainty must remain unavailable even with duplicate/transient evidence"
    );
    assert_starts(&commands, 1);
    assert_eq!((requests, tools), (0, 0));
}

async fn consent_publication_retry_preserves_original_body_and_timestamp_case(owner_save: bool) {
    let f = Fixture::new(true).await;
    // The first insert is held across a wall-clock second before aborting.
    // A retry must not regenerate the approved/requested timestamp.
    f.arm(
        "insert",
        Some("agent_access_requests"),
        1,
        doc! {
            "errorCode":112_i32, "errorLabels":["TransientTransactionError"],
            "blockConnection":true, "blockTimeMS":1200_i32,
        },
    );
    let result = if owner_save {
        f.owner_save(f.original_services(), "stable-payload").await
    } else {
        f.store
            .request_agent_access(f.requester(), proposal())
            .await
    };
    let (fired, commands) = f.clear().await;
    let stored = f
        .independent
        .agent_access_requests
        .find_one(doc! {})
        .await
        .unwrap();
    f.cleanup().await;
    assert!(fired);
    let result = result.expect("aborted request insert must retry its original immutable payload");
    assert_starts(&commands, 2);
    let attempts: Vec<_> = commands
        .iter()
        .filter(|command| command.get_str("insert").ok() == Some("agent_access_requests"))
        .map(|command| command.get_array("documents").unwrap().clone())
        .collect();
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0], attempts[1]);
    assert_eq!(
        crate::store::agent_access_requests::read(&stored.unwrap()).unwrap(),
        result
    );
}

#[path = "publication_retry_tests_cases.rs"]
mod cases;

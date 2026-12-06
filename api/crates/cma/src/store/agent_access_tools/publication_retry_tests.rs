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
    let result = source.confirm_open(&binding, "prepared-session").await;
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
    let quarantine = Arc::new(QuarantineCapacity::for_test_with_options(
        4,
        Duration::from_millis(150),
        f.client_options.clone(),
    ));
    assert!(quarantine.uses_isolated_clients());
    assert_eq!(quarantine.current_epoch(), Some(1));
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
    // on MongoDB; the entire isolated client epoch must rotate and reclaim
    // capacity immediately.
    assert!(matches!(timed_out, Err(AdapterError::Rejected(_))));
    assert_eq!(quarantine.active_cleanup_tasks(), 0);
    assert_eq!(quarantine.retained_sessions(), 0);
    assert_eq!(quarantine.available_slots(), 4);
    assert_eq!(quarantine.epoch_rotations(), 1);
    assert_eq!(quarantine.current_epoch(), Some(2));

    // Start a sibling operation on the freshly rotated client before the delayed
    // kill finishes, then allow the delayed kill to finish and confirm the sibling.
    let sibling_binding = sibling_source
        .resolve(&f.runtime, &sibling_open, 1)
        .await
        .expect("sibling resolve must succeed on rotated isolated client")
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
        "timed-out killSessions must isolate retired client from all subsequent sibling reuse"
    );
    assert!(
        commands[terminal_idx + 1..].iter().any(|command| {
            command.get_str("update").ok() == Some("agent_access_tools")
                && command.get_document("lsid").ok() != Some(timed_out_lsid)
        }),
        "sibling operation must execute on a different lsid"
    );
    assert_eq!(quarantine.epoch_rotations(), 1);
    assert_eq!(quarantine.available_slots(), 4);
    assert_eq!(before, after);
    assert_eq!(sibling_count, 1);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn tool_body_timeout_ambiguous_kill_rotates_client_for_sibling() {
    use crate::store::transaction_terminal::{join_cleanup, QuarantineCapacity};
    use std::time::Duration;

    let f = Fixture::new(false).await;
    let quarantine = Arc::new(QuarantineCapacity::for_test_with_options(
        4,
        Duration::from_millis(150),
        f.client_options.clone(),
    ));
    assert!(quarantine.uses_isolated_clients());
    assert_eq!(quarantine.current_epoch(), Some(1));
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

    let (sibling_id, sibling_open) = admit_sibling_agent(&f, "body_timeout_rotate_sib").await;
    let parent_id = f.state.resource.lineage.sandbox.id.clone();

    // Delay the in-transaction body write (`update` on `agent_access_tools`) and
    // its single background `killSessions` past both operation and kill deadlines.
    f.configure_fail_commands(
        &["update", "killSessions"],
        2,
        doc! {"blockConnection": true, "blockTimeMS": 800_i32},
    )
    .await;

    let (timed_out, parent_released) = join_cleanup(async {
        let timed_out = short_source
            .resolve(&f.runtime, &f.open, f.open_fence())
            .await;
        let parent_released = store
            .agent_writes
            .lock_sandbox_until(
                &parent_id,
                tokio::time::Instant::now() + Duration::from_millis(50),
            )
            .await
            .is_some();
        (timed_out, parent_released)
    })
    .await;

    assert!(matches!(timed_out, Err(AdapterError::Unavailable(_))));
    assert!(
        parent_released,
        "parent Sandbox lock must be released promptly when transaction body times out"
    );
    assert_eq!(quarantine.active_cleanup_tasks(), 0);
    assert_eq!(quarantine.retained_sessions(), 0);
    assert_eq!(quarantine.available_slots(), 4);
    assert_eq!(quarantine.epoch_rotations(), 1);
    assert_eq!(quarantine.current_epoch(), Some(2));

    // Sibling checkout immediately after retirement (before the delayed kill
    // finishes on MongoDB) and confirmation afterwards must succeed on epoch 2.
    let sibling_binding = sibling_source
        .resolve(&f.runtime, &sibling_open, 1)
        .await
        .expect("sibling resolve must succeed on rotated isolated client after body timeout")
        .expect("sibling enrollment returns binding");
    tokio::time::sleep(Duration::from_millis(900)).await;
    sibling_source
        .confirm_open(&sibling_binding, "body-timeout-sibling-session")
        .await
        .expect("sibling confirm_open must succeed after delayed kill finishes");

    let (fired, commands) = f.clear().await;
    let sibling_count = f
        .independent
        .agent_access_tools
        .count_documents(doc! {"agent_id": sibling_id.as_str()})
        .await
        .unwrap();
    f.cleanup().await;

    assert!(fired);
    assert_single_quarantined_kill(&commands, "update");
    let (body_idx, body_cmd) = commands
        .iter()
        .enumerate()
        .find(|(_, command)| command.contains_key("update"))
        .expect("timed-out body update command");
    let timed_out_lsid = body_cmd.get_document("lsid").unwrap();
    assert!(
        commands[body_idx + 1..]
            .iter()
            .all(|command| command.get_document("lsid").ok() != Some(timed_out_lsid)),
        "body-timeout ambiguous kill must isolate retired client from all subsequent reuse or drop-time aborts"
    );
    assert!(
        commands[body_idx + 1..].iter().any(|command| {
            command.get_str("update").ok() == Some("agent_access_tools")
                && command.get_document("lsid").ok() != Some(timed_out_lsid)
        }),
        "sibling operation must execute on a fresh lsid from the rotated client"
    );
    assert_eq!(quarantine.epoch_rotations(), 1);
    assert_eq!(quarantine.available_slots(), 4);
    assert_eq!(sibling_count, 1);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn tool_quarantine_capacity_bounds_sessions_releases_parent_lock_and_recovers() {
    use crate::store::transaction_terminal::{join_cleanup, QuarantineCapacity};
    use std::time::Duration;

    const CAPACITY: usize = 2;
    let f = Fixture::new(false).await;
    let quarantine = Arc::new(QuarantineCapacity::for_test_with_options(
        CAPACITY,
        Duration::from_secs(10),
        f.client_options.clone(),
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

    let mut parent_sandbox = f
        .independent
        .get_sandbox(&parent_id)
        .await
        .unwrap()
        .unwrap();
    let expected_revision = parent_sandbox.revision;
    parent_sandbox.limits.max_agents_per_workspace = 8;
    parent_sandbox.revision += 1;
    f.independent
        .save_sandbox(expected_revision, parent_sandbox)
        .await
        .unwrap();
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
    // quarantine cleanup slots remain genuinely busy while excess callers arrive.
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

        // Invoke excess callers with the full default 4s deadline (`healthy_source`):
        // saturation must fail immediately with the distinct capacity error.
        let started = tokio::time::Instant::now();
        let results = futures_util::future::join_all(
            siblings[2..6]
                .iter()
                .map(|(_, open)| healthy_source.resolve(&f.runtime, open, 1)),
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
    let burst_errors: Vec<_> = burst_results.iter().map(|r| r.as_ref().err()).collect();
    assert!(
        burst_results
            .iter()
            .all(|result| matches!(result, Err(AdapterError::TransactionCleanupCapacityExhausted))),
        "excess callers must fail immediately with TransactionCleanupCapacityExhausted while slots are genuinely busy: {burst_errors:?}"
    );
    assert!(
        burst_elapsed < Duration::from_millis(500),
        "excess callers must fail immediately without waiting out 4s operation deadline: elapsed={burst_elapsed:?}"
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

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn sixty_four_ambiguous_kills_allow_immediate_healthy_enrollment_and_rollback() {
    use crate::sandbox::worker::fenced_timeout::{
        Confirmed, OperationContext, OperationResource, QuiescenceAuthority, QuiescenceEvidence,
        QuiescenceProof, QuiescenceTarget, RollbackCause,
    };
    use crate::store::agent_log_segments::startup_failure::MongoAgentStartupCustody;
    use crate::store::startup_open::StartupRollbackProof;
    use crate::store::transaction_terminal::{
        join_cleanup, kill_session, GuardedTerminal as _, KillHook, QuarantineCapacity,
        QuarantinedSession, DEFAULT_QUARANTINE_CAPACITY,
    };
    use cma_am_mongo_primitives::guarded::{transition_with_fence_where, TransitionOutcome};
    use layer2_core::agent_ownership::{
        AgentPlacementTarget, Member, OwnershipCoordinator, ScopedCandidate, WorkScope,
        PROTOCOL_VERSION,
    };
    use layer2_core::sandbox::lifecycle::OpExecPhase;
    use layer2_core::sandbox::store::AgentWorkerStore as _;
    use layer2_core::sandbox::AgentStatus;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::{Duration, SystemTime};

    const MEMBER: &str = "b5r4-64kills-worker";
    let f = Fixture::new(false).await;
    let fail_kills = Arc::new(AtomicBool::new(true));
    let kill_attempts = Arc::new(AtomicUsize::new(0));
    let hook_fail = Arc::clone(&fail_kills);
    let hook_attempts = Arc::clone(&kill_attempts);
    let hook: KillHook = Arc::new(move |client, lsid| {
        let fail = Arc::clone(&hook_fail);
        let attempts = Arc::clone(&hook_attempts);
        Box::pin(async move {
            attempts.fetch_add(1, Ordering::SeqCst);
            if fail.load(Ordering::SeqCst) {
                return Err(mongodb::error::Error::custom(
                    "injected ambiguous killSessions failure",
                ));
            }
            kill_session(&client, &lsid).await
        })
    });
    let quarantine = Arc::new(
        QuarantineCapacity::for_test_with_options(
            DEFAULT_QUARANTINE_CAPACITY,
            Duration::from_millis(250),
            f.client_options.clone(),
        )
        .with_kill_hook_for_test(hook),
    );
    let store = Arc::new(
        (*f.store)
            .clone()
            .enable_agent_ownership(MEMBER.into())
            .await
            .unwrap()
            .with_transaction_quarantine(Arc::clone(&quarantine)),
    );
    let ownership = store.agent_ownership.as_ref().unwrap().clone();
    let coordinator = OwnershipCoordinator::register(
        ownership,
        Member {
            instance_id: MEMBER.into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://b5r4-64kills.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 8,
        },
    )
    .await
    .unwrap();

    let (enroll_id, enroll_open) = admit_sibling_agent(&f, "after_64_enroll").await;
    let workspace = f.state.resource.lineage.workspace.clone().unwrap();
    let mut rollback_admission = fixtures::admission(&workspace, "after_64_rollback");
    rollback_admission.event_at =
        layer2_core::rfc3339_at(SystemTime::now() - Duration::from_secs(60));
    f.independent.admit_agent(rollback_admission).await.unwrap();
    let rollback_id = AgentId("agt_admission_after_64_rollback".into());
    let rollback_agent = f
        .independent
        .get_agent(&rollback_id)
        .await
        .unwrap()
        .unwrap();

    // Execute 64 ambiguous kills (mixing in-progress transaction body timeouts
    // and terminal-command timeouts) across the full default slot capacity.
    let mut retired_lsids = Vec::with_capacity(DEFAULT_QUARANTINE_CAPACITY);
    for idx in 0..DEFAULT_QUARANTINE_CAPACITY {
        let lsid = join_cleanup(async {
            let slot = quarantine
                .try_reserve()
                .expect("ambiguous kill must reclaim slot immediately without TTL");
            let epoch = quarantine.checkout_client().unwrap();
            let raw = epoch.client().start_session().await.unwrap();
            let lsid = raw.id().clone();
            let (mut session, scope) = QuarantinedSession::new(raw, epoch, slot);
            scope
                .run(async {
                    session.arm();
                    if idx % 2 == 0 {
                        session.as_mut().start_transaction().await.unwrap();
                    }
                    session.quarantine();
                })
                .await;
            lsid
        })
        .await;
        retired_lsids.push(lsid);
    }

    assert_eq!(
        kill_attempts.load(Ordering::SeqCst),
        DEFAULT_QUARANTINE_CAPACITY
    );
    assert_eq!(quarantine.available_slots(), DEFAULT_QUARANTINE_CAPACITY);
    assert_eq!(quarantine.retained_sessions(), 0);
    assert_eq!(quarantine.active_cleanup_tasks(), 0);
    assert_eq!(quarantine.epoch_rotations(), DEFAULT_QUARANTINE_CAPACITY);
    assert_eq!(
        quarantine.current_epoch(),
        Some((DEFAULT_QUARANTINE_CAPACITY + 1) as u64)
    );

    // MongoDB recovers immediately (zero sleep, before any TTL): both a healthy
    // access-tool enrollment and a healthy startup rollback must succeed right away.
    fail_kills.store(false, Ordering::SeqCst);
    let enroll_source = MongoAgentAccessToolSource::new(
        store.clone(),
        "https://control.example.test",
        &crate::store::agent_access_tools::tests::key(9),
    )
    .unwrap();
    let binding = enroll_source
        .resolve(&f.runtime, &enroll_open, 1)
        .await
        .expect("healthy enrollment resolve must succeed immediately after 64 ambiguous kills")
        .expect("enrollment returns binding");
    enroll_source
        .confirm_open(&binding, "after-64-session")
        .await
        .expect(
            "healthy enrollment confirm_open must succeed immediately after 64 ambiguous kills",
        );

    let authority = coordinator
        .acquire_target(&AgentPlacementTarget {
            agent_id: rollback_agent.id.clone(),
            sandbox_id: rollback_agent.sandbox_id.clone(),
        })
        .await
        .unwrap()
        .unwrap();
    let shard = layer2_core::sandbox_shard_id(rollback_agent.sandbox_id.as_str());
    let candidate = ScopedCandidate {
        id: rollback_agent.id.clone(),
        sandbox_id: rollback_agent.sandbox_id.clone(),
        shard_id: shard,
        placement_revision: 1,
    };
    let scope = WorkScope {
        member_instance_id: MEMBER,
        protocol: PROTOCOL_VERSION,
        buckets: &[shard],
        placement_revision: 1,
    };
    let custody = MongoAgentStartupCustody::new(store.clone());
    authority
        .run(async {
            let mut claim = store
                .claim_in(&scope, &candidate, SystemTime::now(), None)
                .await
                .map_err(|error| error.store_error)
                .unwrap()
                .expect("rollback agent startup claim");
            let cause = RollbackCause::EffectRefused;
            let mut session = f.admin.start_session().await.unwrap();
            crate::store::start_transaction(&mut session).await.unwrap();
            assert_eq!(
                transition_with_fence_where(
                    &f.independent.agents,
                    &mut session,
                    claim.agent.id.as_str(),
                    claim.lease.op_fence,
                    "starting",
                    doc! {"op_lease.phase": "executing"},
                    doc! {"$set": {
                        "op_lease.phase": "fencing_rollback",
                        "op_rollback_cause": mongodb::bson::serialize_to_bson(&cause).unwrap(),
                    }},
                )
                .await
                .unwrap(),
                TransitionOutcome::Applied
            );
            session.commit_guarded().await.unwrap();
            claim.lease.phase = OpExecPhase::FencingRollback;
            let runtime_binding = claim.sandbox.runtime.as_ref().unwrap();
            let context = OperationContext {
                sandbox_id: claim.sandbox.id.clone(),
                resource: OperationResource::Agent(claim.agent.id.to_string()),
                lease: claim.lease.clone(),
                owner_epoch: claim.receiver_epoch.unwrap(),
                runtime_generation: runtime_binding.provision_generation.unwrap(),
                attempt: 0,
                quiescence_target: QuiescenceTarget::AgentSlot {
                    runtime_id: runtime_binding.runtime_id.clone(),
                    boot_id: runtime_binding.boot_id.clone().unwrap(),
                    slot: claim.agent.id.to_string(),
                    authority_fence: claim.lease.op_fence,
                },
            };
            let current = || authority.is_current();
            let reserved = custody
                .reserve_startup_purge(&claim, &context, &current)
                .await
                .expect("startup rollback purge reservation must succeed immediately after 64 ambiguous kills")
                .expect("startup purge reservation returns plan");
            let proof = QuiescenceProof::confirm(
                &context,
                QuiescenceEvidence::AgentSlot {
                    authority: QuiescenceAuthority {
                        action_key: context.quiescence_key().as_str().into(),
                        runtime_generation: context.runtime_generation,
                        owner_member: context.lease.owner_member.clone(),
                        owner_epoch: context.owner_epoch,
                    },
                    runtime_id: runtime_binding.runtime_id.clone(),
                    boot_id: runtime_binding.boot_id.clone().unwrap(),
                    slot: claim.agent.id.to_string(),
                    authority_fence: reserved.authority_fence,
                    surviving_processes: 0,
                },
            )
            .expect("matching purge quiescence proof");
            let proof = StartupRollbackProof::Purged(proof);
            let published = custody
                .publish_failed_startup(&claim, &context, &proof, cause, &current)
                .await
                .expect("startup rollback failure publication must succeed immediately after 64 ambiguous kills");
            assert_eq!(published, Confirmed::Applied(()));
        })
        .await
        .unwrap();

    drop(coordinator);
    let (_fired, commands) = f.clear().await;
    let enroll_count = f
        .independent
        .agent_access_tools
        .count_documents(doc! {"agent_id": enroll_id.as_str()})
        .await
        .unwrap();
    let failed_agent = f
        .independent
        .get_agent(&rollback_id)
        .await
        .unwrap()
        .unwrap();
    f.cleanup().await;

    assert_eq!(enroll_count, 1);
    assert_eq!(failed_agent.status, AgentStatus::Failed);
    assert_eq!(quarantine.available_slots(), DEFAULT_QUARANTINE_CAPACITY);
    assert_eq!(quarantine.epoch_rotations(), DEFAULT_QUARANTINE_CAPACITY);
    assert!(
        commands.iter().all(|command| {
            command
                .get_document("lsid")
                .ok()
                .is_none_or(|lsid| !retired_lsids.contains(lsid))
        }),
        "healthy enrollment and rollback after 64 ambiguous kills must never reuse a retired lsid"
    );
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

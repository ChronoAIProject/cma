use super::worktree_successor_tests::advance_slot_generation;
use super::*;
use crate::slot_custodian::tests::{alive, ended, identity, kill_exact, orphan};

const SIBLING: &str = "agent-2";
const PURGE: &str = "/runtime/agents/agent-1/purge";

/// The fixture's Agent program, leaving a detached orphan before it serves.
fn open_with_orphan(fixture: &SlotFixture, fence: u64) -> OpenAgentCompleteRequest {
    let mut open = fixture.open(fence, 'a', "1");
    let script = format!("{}{}", orphan("orphan", false), open.request.launch.args[1]);
    open.request.launch.args[1] = script;
    open
}

fn purge_request(fixture: &SlotFixture, fence: u64) -> FencedRequest<PurgeAgentSlotPayload> {
    fixture.request(
        fence,
        fence,
        PurgeAgentSlotPayload {
            rt_op_id: format!("{fence:064x}"),
            slot: AgentSlot::new(SLOT),
            worktree: Some(WorktreeTarget {
                workspace: "project".into(),
                name: SLOT.into(),
            }),
        },
    )
}

#[tokio::test]
async fn failed_pin_retains_the_durable_writer_until_the_tree_is_proved_empty() {
    use crate::mutation_ledger::{Descendants, Mutation, MutationLifetime, MutationScope};
    use crate::supervisor::agent::receipts::{SlotBinding, SlotWriter};
    use tokio::io::AsyncReadExt as _;

    let fixture = SlotFixture::new().await;
    let slot = fixture.opened().await.receipt.resources.agent_id;
    fixture.stop(2).await;
    let mut binding = SlotBinding::read(&fixture.config, &slot).unwrap().unwrap();
    let ledger = fixture.supervisor.mutations.mutation_ledger().unwrap();
    let operation = "d".repeat(64);
    let permit = ledger
        .admit_mutation(
            3,
            Mutation {
                action: "restart_agent",
                scope: MutationScope::AgentSlot {
                    workspace: binding.workspace.clone(),
                    slot: slot.as_str().into(),
                },
                rt_op_id: operation.clone(),
                originating_fence: 3,
                fingerprint: [0; 32],
                descendants: Descendants::Preserve,
                lifetime: MutationLifetime::Home,
                historical_workspace: None,
                historical_worktree: None,
            },
        )
        .await
        .unwrap()
        .unwrap();
    ledger.begin_mutation(&permit).await.unwrap().unwrap();
    binding.writer = Some(SlotWriter {
        boot: fixture.supervisor.boot_id().into(),
        operation,
    });
    binding.write(&fixture.config).unwrap();

    for code in [
        crate::slot_custodian::EXIT_NOT_EMPTIED,
        crate::slot_custodian::EXIT_CLOSED,
    ] {
        // EOF follows exit. Leave the child unreaped for the real failed-pin cleanup.
        let mut child = tokio::process::Command::new("/bin/sh")
            .args(["-c", "exit \"$1\"", "fixture", &code.to_string()])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdout
            .take()
            .unwrap()
            .read_to_end(&mut Vec::new())
            .await
            .unwrap();
        let error = crate::bridge::refuse_unpinned(
            &mut child,
            std::io::Error::from_raw_os_error(libc::EMFILE),
        );
        let refusal = fixture
            .supervisor
            .refuse_slot_spawn(&permit, &binding, error)
            .await;
        assert_eq!(refusal.err().unwrap().code, "agent_spawn_failed");
        let writer = SlotBinding::read(&fixture.config, &slot)
            .unwrap()
            .unwrap()
            .writer;
        if code == crate::slot_custodian::EXIT_NOT_EMPTIED {
            assert_eq!(
                writer, binding.writer,
                "failed pin must retain the durable writer without zero-live-process proof"
            );
        } else {
            assert!(writer.is_none(), "a proved-empty tree releases the writer");
        }
    }
}

/// Mutation: drop `become_subreaper()` from the custodian. The orphan then
/// leaves the slot's tree and outlives a Purge that reports success.
#[tokio::test]
async fn v4_slot_purge_kills_an_orphaned_detached_session() {
    let fixture = SlotFixture::new().await;
    let _opened: OpenAgentCompleteResponse = fixture
        .post(OPEN_AGENT_COMPLETE_PATH, &open_with_orphan(&fixture, 1))
        .await
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let home = fixture.config.agent_home(SLOT);
    let orphan = identity(&home.join("orphan")).await;
    let program = identity(&home.join("process")).await;
    let bridge = fixture.supervisor.bridge(SLOT).await.unwrap();
    let custodian = bridge.writer_session_identity().unwrap();
    drop(bridge);

    let response = fixture.post(PURGE, &purge_request(&fixture, 2)).await;
    let status = response.status();
    assert!(
        status.is_success(),
        "{status}: {}",
        response.text().await.unwrap()
    );
    for process in [orphan, program, custodian] {
        assert!(!alive(process), "{process:?} survived the purge");
    }
    assert!(!home.exists());
}

/// Mutation: map `SlotCloseError::CustodyLost` to `finality` in
/// `SlotProcess::quiesce`. Stop then answers a retryable 503 that no retry
/// can ever satisfy.
#[tokio::test]
async fn custody_lost_refuses_by_name_then_completes() {
    let fixture = SlotFixture::new().await;
    fixture.opened().await;
    let bridge = fixture.supervisor.bridge(SLOT).await.unwrap();
    let custodian = bridge.writer_session_identity().unwrap();
    let home = fixture.config.agent_home(SLOT);
    let program = identity(&home.join("process")).await;
    assert!(kill_exact(custodian));
    bridge.ended().await;
    drop(bridge);

    // The refusal is final for this boot: a retry observes the same status
    // and never falls back to searching the namespace.
    for _ in 0..2 {
        let refused = fixture
            .post("/runtime/control", &fixture.stop_request(2))
            .await;
        assert_eq!(refused.status(), reqwest::StatusCode::BAD_REQUEST);
        let failure: serde_json::Value = refused.json().await.unwrap();
        assert_eq!(failure["code"], "agent_process_custody_lost");
        assert_eq!(failure["retryable"], false);
    }
    // The program outlived its custodian. A revive ends the namespace that
    // holds it; here the test ends it.
    kill_exact(program);
    assert!(ended(program).await);

    let fixture = advance_slot_generation(fixture, async |config| {
        Supervisor::start(config, SupervisorBoundary::default()).await
    })
    .await;
    fixture.stop(3).await;
    assert!(fixture.supervisor.bridge(SLOT).await.is_none());
    assert!(!alive(custodian));
}

/// Mutation: remove the PID 1 return from `require_prior_writer_absence`.
/// The namespace scan then finds the sibling this boot opened and refuses
/// the Purge as retryable, which it would do on every retry.
#[tokio::test]
#[ignore = "run the test binary as PID 1 in a fresh Linux PID namespace with private procfs"]
async fn v4_revive_purges_the_prior_slot_beside_a_live_sibling() {
    assert_eq!(std::process::id(), 1, "test requires its own PID namespace");
    let fixture = SlotFixture::new().await;
    fixture.bootstrap().await;
    fixture.open_at(2).await;
    let bridge = fixture.supervisor.bridge(SLOT).await.unwrap();
    let prior = bridge.writer_session_identity().unwrap();
    let home = fixture.config.agent_home(SLOT);
    let prior_program = identity(&home.join("process")).await;
    // A revive ends every process of the previous boot with its namespace.
    bridge.terminate().await.unwrap();
    drop(bridge);
    assert!(!alive(prior));
    assert!(ended(prior_program).await);
    let boundary = SupervisorBoundary::install().unwrap();
    boundary.require_no_writers().unwrap();
    let fixture = advance_slot_generation(fixture, async |config| {
        Supervisor::start(config, boundary).await
    })
    .await;

    let mut sibling = fixture.open(3, 'e', "1");
    sibling.request.resources.agent_id = AgentSlot::new(SIBLING);
    sibling.request.resources.worktree.name = SIBLING.into();
    let _opened: OpenAgentCompleteResponse = fixture
        .post(OPEN_AGENT_COMPLETE_PATH, &sibling)
        .await
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let sibling_bridge = fixture.supervisor.bridge(SIBLING).await.unwrap();
    let sibling_custodian = sibling_bridge.writer_session_identity().unwrap();
    drop(sibling_bridge);
    let sibling_home = fixture.config.agent_home(SIBLING);
    let sibling_program = identity(&sibling_home.join("process")).await;

    let response = fixture.post(PURGE, &purge_request(&fixture, 4)).await;
    let status = response.status();
    assert!(
        status.is_success(),
        "{status}: {}",
        response.text().await.unwrap()
    );
    assert!(!home.exists());
    assert!(alive(sibling_custodian));
    assert!(alive(sibling_program));

    let stop = ControlRequest::StopAgent(fixture.request(
        5,
        5,
        StopAgentPayload {
            rt_op_id: "f".repeat(64),
            slot: AgentSlot::new(SIBLING),
        },
    ));
    let stopped: ControlResponse = fixture
        .post("/runtime/control", &stop)
        .await
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(matches!(stopped, ControlResponse::StopAgent(_)));
    assert!(!alive(sibling_custodian));
    assert!(!alive(sibling_program));
}

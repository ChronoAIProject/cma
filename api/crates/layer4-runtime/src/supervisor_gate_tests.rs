use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc, Mutex as StdMutex,
};
use std::time::Duration;

use tokio::sync::{Barrier, Notify};

use crate::mutation_ledger::{Descendants, Mutation, MutationLifetime, MutationScope};
use crate::supervisor::indexed_tests::fixture::retained_config;
use crate::supervisor::{MutationExecutor, Supervisor};
use crate::writer_fence::SupervisorBoundary;

fn slot_mutation(slot: &str, action: &'static str, op_char: char, fence: u64) -> Mutation {
    Mutation {
        scope: MutationScope::AgentSlot {
            workspace: "workspace".into(),
            slot: slot.into(),
        },
        action,
        rt_op_id: op_char.to_string().repeat(64),
        originating_fence: fence,
        fingerprint: [op_char as u8; 32],
        descendants: Descendants::Preserve,
        lifetime: MutationLifetime::Home,
        historical_workspace: Some("project".into()),
        historical_worktree: Some(slot.into()),
    }
}

fn sandbox_mutation(action: &'static str, op_char: char, fence: u64) -> Mutation {
    Mutation {
        scope: MutationScope::Sandbox,
        action,
        rt_op_id: op_char.to_string().repeat(64),
        originating_fence: fence,
        fingerprint: [op_char as u8; 32],
        descendants: Descendants::Preserve,
        lifetime: MutationLifetime::Home,
        historical_workspace: None,
        historical_worktree: None,
    }
}

struct BarrierPayload {
    barrier: Arc<Barrier>,
    in_flight: Arc<AtomicUsize>,
    max_in_flight: Arc<AtomicUsize>,
}

struct GateStepPayload {
    label_enter: &'static str,
    label_exit: &'static str,
    entered: Arc<Notify>,
    release: Option<Arc<Notify>>,
    in_flight: Option<Arc<AtomicUsize>>,
    max_in_flight: Option<Arc<AtomicUsize>>,
    entered_flag: Option<Arc<AtomicBool>>,
    events: Option<Arc<StdMutex<Vec<&'static str>>>>,
}

fn barrier_effect() -> MutationExecutor<BarrierPayload, serde_json::Value> {
    |_supervisor, _permit, started, payload| {
        Box::pin(async move {
            assert!(!started);
            let active = payload.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            payload.max_in_flight.fetch_max(active, Ordering::SeqCst);
            payload.barrier.wait().await;
            payload.in_flight.fetch_sub(1, Ordering::SeqCst);
            Ok(Ok(serde_json::json!({"ok": true})))
        })
    }
}

fn step_effect() -> MutationExecutor<GateStepPayload, serde_json::Value> {
    |_supervisor, _permit, started, payload| {
        Box::pin(async move {
            assert!(!started);
            if let Some(in_flight) = &payload.in_flight {
                let active = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                if let Some(max) = &payload.max_in_flight {
                    max.fetch_max(active, Ordering::SeqCst);
                }
            }
            if let Some(flag) = &payload.entered_flag {
                flag.store(true, Ordering::SeqCst);
            }
            if let Some(events) = &payload.events {
                events.lock().unwrap().push(payload.label_enter);
            }
            payload.entered.notify_one();
            if let Some(release) = payload.release {
                release.notified().await;
            }
            if let Some(events) = &payload.events {
                events.lock().unwrap().push(payload.label_exit);
            }
            if let Some(in_flight) = &payload.in_flight {
                in_flight.fetch_sub(1, Ordering::SeqCst);
            }
            Ok(Ok(serde_json::json!({"ok": true})))
        })
    }
}

#[tokio::test]
async fn distinct_agent_slot_mutations_run_concurrently() {
    let root = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("cma-gate-distinct-{}", uuid::Uuid::new_v4()));
    let supervisor = Supervisor::start(retained_config(&root), SupervisorBoundary::default())
        .await
        .unwrap();

    let barrier = Arc::new(Barrier::new(2));
    let in_flight = Arc::new(AtomicUsize::new(0));
    let max_in_flight = Arc::new(AtomicUsize::new(0));

    let make_payload = || BarrierPayload {
        barrier: Arc::clone(&barrier),
        in_flight: Arc::clone(&in_flight),
        max_in_flight: Arc::clone(&max_in_flight),
    };

    let first = supervisor.dispatch_mutation(
        1,
        slot_mutation("slot-a", "open_agent_complete", '1', 1),
        make_payload(),
        None,
        barrier_effect(),
    );
    let second = supervisor.dispatch_mutation(
        1,
        slot_mutation("slot-b", "open_agent_complete", '2', 1),
        make_payload(),
        None,
        barrier_effect(),
    );

    let (first, second) = tokio::time::timeout(Duration::from_secs(3), async {
        tokio::join!(first, second)
    })
    .await
    .expect("distinct agent slots must enter concurrently without serializing");
    assert_eq!(first.unwrap().unwrap()["ok"], true);
    assert_eq!(second.unwrap().unwrap()["ok"], true);
    assert_eq!(max_in_flight.load(Ordering::SeqCst), 2);

    // An exclusive removal writer guard still fences shared slot mutations.
    let held = supervisor.removal_writer_guard().unwrap();
    let blocked = supervisor
        .dispatch_mutation(
            2,
            slot_mutation("slot-c", "open_agent_complete", '3', 2),
            GateStepPayload {
                label_enter: "c-enter",
                label_exit: "c-exit",
                entered: Arc::new(Notify::new()),
                release: None,
                in_flight: None,
                max_in_flight: None,
                entered_flag: None,
                events: None,
            },
            None,
            step_effect(),
        )
        .await
        .unwrap_err();
    assert_eq!(blocked.code, "workspace_removal_writer_busy");
    drop(held);

    drop(supervisor);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn same_agent_slot_mutations_serialize_strictly() {
    let root = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("cma-gate-same-slot-{}", uuid::Uuid::new_v4()));
    let supervisor = Supervisor::start(retained_config(&root), SupervisorBoundary::default())
        .await
        .unwrap();

    let first_entered = Arc::new(Notify::new());
    let release_first = Arc::new(Notify::new());
    let second_entered = Arc::new(AtomicBool::new(false));
    let in_flight = Arc::new(AtomicUsize::new(0));
    let max_in_flight = Arc::new(AtomicUsize::new(0));

    let first = tokio::spawn({
        let supervisor = Arc::clone(&supervisor);
        let entered = Arc::clone(&first_entered);
        let release = Arc::clone(&release_first);
        let in_flight = Arc::clone(&in_flight);
        let max_in_flight = Arc::clone(&max_in_flight);
        async move {
            supervisor
                .dispatch_mutation(
                    1,
                    slot_mutation("slot-same", "open_agent_complete", '1', 1),
                    GateStepPayload {
                        label_enter: "first-enter",
                        label_exit: "first-exit",
                        entered,
                        release: Some(release),
                        in_flight: Some(in_flight),
                        max_in_flight: Some(max_in_flight),
                        entered_flag: None,
                        events: None,
                    },
                    None,
                    step_effect(),
                )
                .await
        }
    });

    tokio::time::timeout(Duration::from_secs(3), first_entered.notified())
        .await
        .unwrap();

    let mut second = Box::pin(supervisor.dispatch_mutation(
        2,
        slot_mutation("slot-same", "open_agent_complete", '2', 2),
        GateStepPayload {
            label_enter: "second-enter",
            label_exit: "second-exit",
            entered: Arc::new(Notify::new()),
            release: None,
            in_flight: Some(Arc::clone(&in_flight)),
            max_in_flight: Some(Arc::clone(&max_in_flight)),
            entered_flag: Some(Arc::clone(&second_entered)),
            events: None,
        },
        None,
        step_effect(),
    ));

    assert!(futures_util::poll!(second.as_mut()).is_pending());
    assert!(!second_entered.load(Ordering::SeqCst));

    release_first.notify_one();
    let (first_res, second_res) = tokio::time::timeout(Duration::from_secs(3), async {
        tokio::join!(first, second)
    })
    .await
    .unwrap();
    assert_eq!(first_res.unwrap().unwrap().unwrap()["ok"], true);
    assert_eq!(second_res.unwrap().unwrap()["ok"], true);
    assert!(second_entered.load(Ordering::SeqCst));
    assert_eq!(max_in_flight.load(Ordering::SeqCst), 1);

    drop(supervisor);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn sandbox_write_waits_for_in_flight_slot_and_blocks_new_slots() {
    let root = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("cma-gate-sandbox-write-{}", uuid::Uuid::new_v4()));
    let supervisor = Supervisor::start(retained_config(&root), SupervisorBoundary::default())
        .await
        .unwrap();

    let events = Arc::new(StdMutex::new(Vec::new()));
    let slot1_entered = Arc::new(Notify::new());
    let release_slot1 = Arc::new(Notify::new());
    let sandbox_entered = Arc::new(Notify::new());
    let release_sandbox = Arc::new(Notify::new());

    let slot1 = tokio::spawn({
        let supervisor = Arc::clone(&supervisor);
        let entered = Arc::clone(&slot1_entered);
        let release = Arc::clone(&release_slot1);
        let events = Arc::clone(&events);
        async move {
            supervisor
                .dispatch_mutation(
                    1,
                    slot_mutation("slot-1", "open_agent_complete", '1', 1),
                    GateStepPayload {
                        label_enter: "slot-1-enter",
                        label_exit: "slot-1-exit",
                        entered,
                        release: Some(release),
                        in_flight: None,
                        max_in_flight: None,
                        entered_flag: None,
                        events: Some(events),
                    },
                    None,
                    step_effect(),
                )
                .await
        }
    });

    tokio::time::timeout(Duration::from_secs(3), slot1_entered.notified())
        .await
        .unwrap();

    let mut sandbox = Box::pin(supervisor.dispatch_mutation(
        1,
        sandbox_mutation("sandbox_exclusive", '2', 1),
        GateStepPayload {
            label_enter: "sandbox-enter",
            label_exit: "sandbox-exit",
            entered: Arc::clone(&sandbox_entered),
            release: Some(Arc::clone(&release_sandbox)),
            in_flight: None,
            max_in_flight: None,
            entered_flag: None,
            events: Some(Arc::clone(&events)),
        },
        None,
        step_effect(),
    ));
    assert!(futures_util::poll!(sandbox.as_mut()).is_pending());
    assert_eq!(*events.lock().unwrap(), vec!["slot-1-enter"]);

    let mut slot2 = Box::pin(supervisor.dispatch_mutation(
        1,
        slot_mutation("slot-2", "open_agent_complete", '3', 1),
        GateStepPayload {
            label_enter: "slot-2-enter",
            label_exit: "slot-2-exit",
            entered: Arc::new(Notify::new()),
            release: None,
            in_flight: None,
            max_in_flight: None,
            entered_flag: None,
            events: Some(Arc::clone(&events)),
        },
        None,
        step_effect(),
    ));
    assert!(futures_util::poll!(slot2.as_mut()).is_pending());
    assert_eq!(*events.lock().unwrap(), vec!["slot-1-enter"]);

    release_slot1.notify_one();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(3), slot1)
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .unwrap()["ok"],
        true
    );

    tokio::time::timeout(Duration::from_secs(3), async {
        tokio::select! {
            _ = sandbox.as_mut() => panic!("sandbox mutation finished before release"),
            _ = sandbox_entered.notified() => {}
        }
    })
    .await
    .unwrap();

    assert!(futures_util::poll!(slot2.as_mut()).is_pending());
    assert_eq!(
        *events.lock().unwrap(),
        vec!["slot-1-enter", "slot-1-exit", "sandbox-enter"]
    );

    release_sandbox.notify_one();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(3), sandbox)
            .await
            .unwrap()
            .unwrap()
            .unwrap()["ok"],
        true
    );
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(3), slot2)
            .await
            .unwrap()
            .unwrap()
            .unwrap()["ok"],
        true
    );
    assert_eq!(
        *events.lock().unwrap(),
        vec![
            "slot-1-enter",
            "slot-1-exit",
            "sandbox-enter",
            "sandbox-exit",
            "slot-2-enter",
            "slot-2-exit",
        ]
    );

    drop(supervisor);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn stop_agent_action_waits_for_in_flight_distinct_slot_open() {
    let root = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("cma-gate-stop-exclusive-{}", uuid::Uuid::new_v4()));
    let supervisor = Supervisor::start(retained_config(&root), SupervisorBoundary::default())
        .await
        .unwrap();

    let open_entered = Arc::new(Notify::new());
    let release_open = Arc::new(Notify::new());
    let stop_entered = Arc::new(AtomicBool::new(false));

    let open = tokio::spawn({
        let supervisor = Arc::clone(&supervisor);
        let entered = Arc::clone(&open_entered);
        let release = Arc::clone(&release_open);
        async move {
            supervisor
                .dispatch_mutation(
                    1,
                    slot_mutation("slot-a", "open_agent_complete", '1', 1),
                    GateStepPayload {
                        label_enter: "open-enter",
                        label_exit: "open-exit",
                        entered,
                        release: Some(release),
                        in_flight: None,
                        max_in_flight: None,
                        entered_flag: None,
                        events: None,
                    },
                    None,
                    step_effect(),
                )
                .await
        }
    });

    tokio::time::timeout(Duration::from_secs(3), open_entered.notified())
        .await
        .unwrap();

    let mut stop = Box::pin(supervisor.dispatch_mutation(
        1,
        slot_mutation("slot-b", "stop_agent", '2', 1),
        GateStepPayload {
            label_enter: "stop-enter",
            label_exit: "stop-exit",
            entered: Arc::new(Notify::new()),
            release: None,
            in_flight: None,
            max_in_flight: None,
            entered_flag: Some(Arc::clone(&stop_entered)),
            events: None,
        },
        None,
        step_effect(),
    ));

    assert!(futures_util::poll!(stop.as_mut()).is_pending());
    assert!(!stop_entered.load(Ordering::SeqCst));

    release_open.notify_one();
    let (open_res, stop_res) =
        tokio::time::timeout(Duration::from_secs(3), async { tokio::join!(open, stop) })
            .await
            .unwrap();
    assert_eq!(open_res.unwrap().unwrap().unwrap()["ok"], true);
    assert_eq!(stop_res.unwrap().unwrap()["ok"], true);
    assert!(stop_entered.load(Ordering::SeqCst));

    drop(supervisor);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn restart_prior_boot_absence_scan_waits_for_worktree_gate_holder() {
    use crate::supervisor::agent::receipts::{DirectoryIdentity, SlotBinding, SlotWriter};
    use layer3_adapter::wire::v4::{
        AgentProcessPlan, PreparedAgentResources, ReopenAgent, RestartAgentPayload, WorktreeTarget,
    };
    use layer3_adapter::{AgentSlot, ConversationId};
    use std::collections::BTreeMap;

    let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
        "cma-gate-restart-worktree-{}",
        uuid::Uuid::new_v4()
    ));
    let supervisor = Supervisor::start(retained_config(&root), SupervisorBoundary::default())
        .await
        .unwrap();

    let slot = AgentSlot::new("slot-restart");
    let workspace_id = "workspace";
    let repo_name = "project";
    let repo_info = supervisor.config.home.join(repo_name).join(".git/info");
    std::fs::create_dir_all(&repo_info).unwrap();
    std::fs::write(repo_info.join("cma-workspace-id"), workspace_id).unwrap();

    let worktree = crate::worktree::expected_path(&supervisor.config.home, repo_name, "shared");
    std::fs::create_dir_all(&worktree).unwrap();
    let home = supervisor.config.agent_home(slot.as_str());
    std::fs::create_dir_all(home.join("sessions")).unwrap();
    let conversation = ConversationId::new("conv-restart-1");
    std::fs::write(
        home.join("sessions/rollout.jsonl"),
        br#"{"payload":{"id":"conv-restart-1"}}
"#,
    )
    .unwrap();

    let op_id = "1".repeat(64);
    let resources = PreparedAgentResources {
        agent_id: slot.clone(),
        worktree_path: worktree.to_string_lossy().into_owned(),
        branch: crate::worktree::slot_branch("shared", &op_id),
        base_commit: "a".repeat(40),
        home: home.to_string_lossy().into_owned(),
    };
    SlotBinding {
        slot: slot.clone(),
        workspace: workspace_id.into(),
        worktree: WorktreeTarget {
            workspace: repo_name.into(),
            name: "shared".into(),
        },
        operation: op_id.clone(),
        resources: Some(resources),
        home_identity: DirectoryIdentity::inspect(&home).unwrap(),
        home_plan_digest: None,
        home_adoption: None,
        worktree_identity: DirectoryIdentity::inspect(&worktree).unwrap(),
        worktree_stage_attempt: 0,
        worktree_conflict_cleanup: false,
        checkout_refusal: None,
        registration: None,
        conversation: Some(conversation.clone()),
        // Same-boot recorded writer forces require_prior_writer_absence to fail
        // deterministically without spawning a child, proving the scan waits on worktree_gate.
        writer: Some(SlotWriter {
            boot: supervisor.boot_id().into(),
            operation: op_id,
        }),
    }
    .write(&supervisor.config)
    .unwrap();

    // Simulate a sibling slot holding worktree_gate while running a Git child.
    let sibling_worktree = supervisor.worktree_gate.lock().await;

    let payload = RestartAgentPayload {
        rt_op_id: "2".repeat(64),
        agent: ReopenAgent {
            agent_id: slot,
            cwd: worktree.to_string_lossy().into_owned(),
            home: home.to_string_lossy().into_owned(),
            conversation_id: conversation,
            launch: AgentProcessPlan {
                program: "/bin/true".into(),
                args: Vec::new(),
                env: BTreeMap::new(),
            },
        },
    };
    let mut restart = Box::pin(supervisor.dispatch_mutation(
        1,
        slot_mutation("slot-restart", "restart_agent", '2', 1),
        payload,
        None,
        |supervisor, permit, started, payload| {
            Box::pin(supervisor.restart_agent_effect(permit, started, payload))
        },
    ));

    assert!(
        tokio::time::timeout(Duration::from_millis(80), restart.as_mut())
            .await
            .is_err(),
        "restart_agent must wait for an in-flight sibling worktree_gate holder before scanning"
    );
    assert!(
        supervisor.spawn_slot_gate.try_lock().is_ok(),
        "restart_agent must acquire worktree_gate before spawn_slot_gate"
    );

    drop(sibling_worktree);

    let error = tokio::time::timeout(Duration::from_secs(3), restart)
        .await
        .expect("restart_agent must proceed once worktree_gate is released")
        .unwrap_err();
    assert_eq!(error.code, "agent_process_finality_unconfirmed");

    drop(supervisor);
    std::fs::remove_dir_all(root).unwrap();
}

fn init_gate_test_git_repo(repo: &std::path::Path, workspace_id: &str) {
    std::fs::create_dir_all(repo).unwrap();
    let run_git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .current_dir(repo)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?} failed: {output:?}");
    };
    run_git(&["init"]);
    run_git(&[
        "-c",
        "user.name=Test",
        "-c",
        "user.email=test@example.com",
        "commit",
        "--allow-empty",
        "-m",
        "init",
    ]);
    std::fs::create_dir_all(repo.join(".git/info")).unwrap();
    std::fs::write(repo.join(".git/info/cma-workspace-id"), workspace_id).unwrap();
}

#[tokio::test]
async fn concurrent_same_worktree_target_publish_leaves_no_loser_stage_or_registration() {
    use crate::supervisor::agent::receipts::{
        slot_registration, worktree_stage, DirectoryIdentity, SlotBinding,
    };
    use crate::supervisor::agent_validation::inspect_staged_worktree;
    use layer3_adapter::wire::v4::{AgentResourcePlan, PreparedAgentResources, WorktreeTarget};
    use layer3_adapter::AgentSlot;

    let root = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("cma-gate-worktree-race-{}", uuid::Uuid::new_v4()));
    let supervisor = Supervisor::start(retained_config(&root), SupervisorBoundary::default())
        .await
        .unwrap();
    let repo = supervisor.config.home.join("project");
    init_gate_test_git_repo(&repo, "workspace");

    // Part A: Two distinct slots concurrently preparing the exact same worktree target.
    let shared_target = WorktreeTarget {
        workspace: "project".into(),
        name: "shared-target".into(),
    };
    let make_plan = |slot: &str| AgentResourcePlan {
        agent_id: AgentSlot::new(slot),
        worktree: shared_target.clone(),
        base: "HEAD".into(),
        files: Vec::new(),
        symlinks: Vec::new(),
        skills: Vec::new(),
    };
    let prepare_effect: MutationExecutor<(String, AgentResourcePlan), serde_json::Value> =
        |supervisor, permit, _started, (operation, plan)| {
            Box::pin(async move {
                match supervisor
                    .prepare_slot_artifacts(permit, &operation, plan)
                    .await?
                {
                    Ok(_) => Ok(Ok(serde_json::json!({"published": true}))),
                    Err(refusal) => Ok(Err(refusal)),
                }
            })
        };
    let op_a = "1".repeat(64);
    let op_b = "2".repeat(64);
    let (res_a, res_b) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(
            supervisor.dispatch_mutation(
                1,
                slot_mutation("slot-a", "open_agent_complete", '1', 1),
                (op_a.clone(), make_plan("slot-a")),
                None,
                prepare_effect,
            ),
            supervisor.dispatch_mutation(
                1,
                slot_mutation("slot-b", "open_agent_complete", '2', 1),
                (op_b.clone(), make_plan("slot-b")),
                None,
                prepare_effect,
            ),
        )
    })
    .await
    .expect("concurrent distinct slots must serialize cleanly on worktree_gate");

    let (winner_op, loser_slot, loser_op) = match (res_a, res_b) {
        (Ok(Ok(_)), Err(error)) => {
            assert_eq!(error.code, "agent_slot_identity_changed");
            (op_a, "slot-b", op_b)
        }
        (Err(error), Ok(Ok(_))) => {
            assert_eq!(error.code, "agent_slot_identity_changed");
            (op_b, "slot-a", op_a)
        }
        other => panic!("expected exactly one winner and one target conflict loser: {other:?}"),
    };

    let published_a =
        crate::worktree::expected_path(&supervisor.config.home, "project", "shared-target");
    assert!(published_a.is_dir());
    assert!(!worktree_stage(&supervisor.config.home, &loser_op)
        .unwrap()
        .exists());
    assert!(
        SlotBinding::read(&supervisor.config, &AgentSlot::new(loser_slot))
            .unwrap()
            .is_none()
    );
    let regs: Vec<_> = std::fs::read_dir(repo.join(".git/worktrees"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(regs.len(), 1, "only winner Git registration may remain");
    assert_eq!(
        std::fs::read_to_string(regs[0].join("locked"))
            .unwrap()
            .trim_end(),
        winner_op
    );
    assert_eq!(
        std::fs::read_to_string(regs[0].join("gitdir"))
            .unwrap()
            .trim_end(),
        published_a.join(".git").to_str().unwrap()
    );
    let branches_a = std::process::Command::new("git")
        .current_dir(&repo)
        .args([
            "for-each-ref",
            "--format=%(refname)",
            "refs/heads/cma/shared-target-*",
        ])
        .output()
        .unwrap();
    assert!(branches_a.status.success());
    let branch_list_a: Vec<_> = String::from_utf8(branches_a.stdout)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(
        branch_list_a,
        vec![format!(
            "refs/heads/{}",
            crate::worktree::slot_branch("shared-target", &winner_op)
        )]
    );

    // Part B: Even if two distinct slots already hold staged checkouts + Git
    // registrations for the same target, concurrent publication serializes under
    // worktree_gate and removes the loser's stage, Git registration, and branch.
    let staged_target = WorktreeTarget {
        workspace: "project".into(),
        name: "shared-staged".into(),
    };
    let published_b =
        crate::worktree::expected_path(&supervisor.config.home, "project", "shared-staged");
    let op_c = "3".repeat(64);
    let op_d = "4".repeat(64);

    let stage_binding = |slot_name: &str, op: &str| {
        let config = supervisor.config.clone();
        let target = staged_target.clone();
        let published = published_b.clone();
        let slot_name = slot_name.to_owned();
        let op = op.to_owned();
        async move {
            let stage = worktree_stage(&config.home, &op).unwrap();
            let tree = crate::worktree::stage_resource(
                &config.home,
                config.allow_local_git,
                &target,
                "HEAD",
                &op,
                stage.clone(),
            )
            .await
            .unwrap();
            inspect_staged_worktree(&config, &target, &stage, &op, &tree.base_commit)
                .await
                .unwrap()
                .unwrap();
            let reg = slot_registration(&config.home, &target, &stage, &op)
                .unwrap()
                .unwrap();
            let reg_id = DirectoryIdentity::inspect(&reg).unwrap().unwrap();
            let slot = AgentSlot::new(slot_name);
            let binding = SlotBinding {
                slot: slot.clone(),
                workspace: "workspace".into(),
                worktree: target,
                operation: op,
                resources: Some(PreparedAgentResources {
                    agent_id: slot.clone(),
                    worktree_path: published.to_string_lossy().into_owned(),
                    branch: tree.branch,
                    base_commit: tree.base_commit,
                    home: config
                        .agent_home(slot.as_str())
                        .to_string_lossy()
                        .into_owned(),
                }),
                home_identity: None,
                home_plan_digest: None,
                home_adoption: None,
                worktree_identity: DirectoryIdentity::inspect(&stage).unwrap(),
                worktree_stage_attempt: 0,
                worktree_conflict_cleanup: false,
                checkout_refusal: None,
                registration: Some((reg.clone(), reg_id)),
                conversation: None,
                writer: None,
            };
            binding.write(&config).unwrap();
            (binding, stage, reg)
        }
    };

    let (binding_c, stage_c, reg_c) = stage_binding("slot-c", &op_c).await;
    let (binding_d, stage_d, reg_d) = stage_binding("slot-d", &op_d).await;
    assert!(stage_c.is_dir() && reg_c.is_dir());
    assert!(stage_d.is_dir() && reg_d.is_dir());

    let publish_effect: MutationExecutor<SlotBinding, serde_json::Value> =
        |supervisor, permit, _started, binding| {
            Box::pin(async move {
                match supervisor.publish_slot_worktree(permit, &binding).await? {
                    Ok(()) => Ok(Ok(serde_json::json!({"published": true}))),
                    Err(refusal) => Ok(Err(refusal)),
                }
            })
        };
    let (res_c, res_d) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(
            supervisor.dispatch_mutation(
                1,
                slot_mutation("slot-c", "open_agent_complete", '3', 1),
                binding_c.clone(),
                None,
                publish_effect,
            ),
            supervisor.dispatch_mutation(
                1,
                slot_mutation("slot-d", "open_agent_complete", '4', 1),
                binding_d.clone(),
                None,
                publish_effect,
            ),
        )
    })
    .await
    .expect("concurrent staged publication must serialize on worktree_gate");

    let (win_binding, win_reg, lose_binding, lose_stage, lose_reg) = match (res_c, res_d) {
        (Ok(Ok(_)), Err(error)) => {
            assert_eq!(error.code, "agent_slot_identity_changed");
            (binding_c, reg_c, binding_d, stage_d, reg_d)
        }
        (Err(error), Ok(Ok(_))) => {
            assert_eq!(error.code, "agent_slot_identity_changed");
            (binding_d, reg_d, binding_c, stage_c, reg_c)
        }
        other => panic!("expected exactly one publisher winner and one loser: {other:?}"),
    };

    assert!(published_b.is_dir());
    win_binding
        .worktree_identity
        .unwrap()
        .require(&published_b)
        .unwrap();
    assert!(win_reg.is_dir());
    assert_eq!(
        std::fs::read_to_string(win_reg.join("gitdir"))
            .unwrap()
            .trim_end(),
        published_b.join(".git").to_str().unwrap()
    );
    assert!(
        !lose_stage.exists(),
        "loser staged checkout must be cleaned up inside worktree_gate"
    );
    assert!(
        !lose_reg.exists(),
        "loser Git registration must be cleaned up inside worktree_gate"
    );
    assert!(
        SlotBinding::read(&supervisor.config, &lose_binding.slot)
            .unwrap()
            .is_none(),
        "loser unpublished slot record must be removed"
    );
    let branches_b = std::process::Command::new("git")
        .current_dir(&repo)
        .args([
            "for-each-ref",
            "--format=%(refname)",
            "refs/heads/cma/shared-staged-*",
        ])
        .output()
        .unwrap();
    assert!(branches_b.status.success());
    let branch_list_b: Vec<_> = String::from_utf8(branches_b.stdout)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(
        branch_list_b,
        vec![format!(
            "refs/heads/{}",
            crate::worktree::slot_branch("shared-staged", &win_binding.operation)
        )]
    );

    drop(supervisor);
    std::fs::remove_dir_all(root).unwrap();
}

async fn stage_gate_test_binding(
    config: &crate::config::RuntimeConfig,
    target: &layer3_adapter::wire::v4::WorktreeTarget,
    slot_name: &str,
    op: &str,
) -> (
    crate::supervisor::agent::receipts::SlotBinding,
    std::path::PathBuf,
    std::path::PathBuf,
) {
    stage_gate_test_binding_for_workspace(config, "workspace", target, slot_name, op).await
}

async fn stage_gate_test_binding_for_workspace(
    config: &crate::config::RuntimeConfig,
    workspace_id: &str,
    target: &layer3_adapter::wire::v4::WorktreeTarget,
    slot_name: &str,
    op: &str,
) -> (
    crate::supervisor::agent::receipts::SlotBinding,
    std::path::PathBuf,
    std::path::PathBuf,
) {
    use crate::supervisor::agent::receipts::{
        slot_registration, worktree_stage, DirectoryIdentity, SlotBinding,
    };
    use crate::supervisor::agent_validation::inspect_staged_worktree;
    use layer3_adapter::wire::v4::PreparedAgentResources;
    use layer3_adapter::AgentSlot;

    let published = crate::worktree::expected_path(&config.home, &target.workspace, &target.name);
    let stage = worktree_stage(&config.home, op).unwrap();
    let tree = crate::worktree::stage_resource(
        &config.home,
        config.allow_local_git,
        target,
        "HEAD",
        op,
        stage.clone(),
    )
    .await
    .unwrap();
    inspect_staged_worktree(config, target, &stage, op, &tree.base_commit)
        .await
        .unwrap()
        .unwrap();
    let reg = slot_registration(&config.home, target, &stage, op)
        .unwrap()
        .unwrap();
    let reg_id = DirectoryIdentity::inspect(&reg).unwrap().unwrap();
    let slot = AgentSlot::new(slot_name);
    let binding = SlotBinding {
        slot: slot.clone(),
        workspace: workspace_id.into(),
        worktree: target.clone(),
        operation: op.to_owned(),
        resources: Some(PreparedAgentResources {
            agent_id: slot.clone(),
            worktree_path: published.to_string_lossy().into_owned(),
            branch: tree.branch,
            base_commit: tree.base_commit,
            home: config
                .agent_home(slot.as_str())
                .to_string_lossy()
                .into_owned(),
        }),
        home_identity: None,
        home_plan_digest: None,
        home_adoption: None,
        worktree_identity: DirectoryIdentity::inspect(&stage).unwrap(),
        worktree_stage_attempt: 0,
        worktree_conflict_cleanup: false,
        checkout_refusal: None,
        registration: Some((reg.clone(), reg_id)),
        conversation: None,
        writer: None,
    };
    binding.write(config).unwrap();
    (binding, stage, reg)
}

fn gate_test_slot_branches(repo: &std::path::Path, target_name: &str) -> Vec<String> {
    let pattern = format!("refs/heads/cma/{target_name}-*");
    let output = std::process::Command::new("git")
        .current_dir(repo)
        .args(["for-each-ref", "--format=%(refname)", pattern.as_str()])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

#[tokio::test]
async fn conflict_cleanup_keeps_slot_record_until_branch_deletion_and_resumes_on_replay() {
    use crate::supervisor::agent::receipts::SlotBinding;
    use layer3_adapter::wire::v4::WorktreeTarget;

    let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
        "cma-gate-conflict-branch-retry-{}",
        uuid::Uuid::new_v4()
    ));
    let supervisor = Supervisor::start(retained_config(&root), SupervisorBoundary::default())
        .await
        .unwrap();
    let repo = supervisor.config.home.join("project");
    init_gate_test_git_repo(&repo, "workspace");

    let target = WorktreeTarget {
        workspace: "project".into(),
        name: "shared-retry".into(),
    };
    let op_win = "5".repeat(64);
    let op_lose = "6".repeat(64);
    let (win_binding, _win_stage, win_reg) =
        stage_gate_test_binding(&supervisor.config, &target, "slot-win", &op_win).await;
    let (lose_binding, lose_stage, lose_reg) =
        stage_gate_test_binding(&supervisor.config, &target, "slot-lose", &op_lose).await;

    let publish_effect: MutationExecutor<SlotBinding, serde_json::Value> =
        |supervisor, permit, _started, binding| {
            Box::pin(async move {
                match supervisor.publish_slot_worktree(permit, &binding).await? {
                    Ok(()) => Ok(Ok(serde_json::json!({"published": true}))),
                    Err(refusal) => Ok(Err(refusal)),
                }
            })
        };

    // Publish winner cleanly first.
    let win_res = supervisor
        .dispatch_mutation(
            1,
            slot_mutation("slot-win", "open_agent_complete", '5', 1),
            win_binding.clone(),
            None,
            publish_effect,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(win_res["published"], true);

    // Block loser's Git branch deletion deterministically via its ref lock file.
    let loser_branch = crate::worktree::slot_branch("shared-retry", &op_lose);
    let winner_branch = crate::worktree::slot_branch("shared-retry", &op_win);
    let branch_lock = repo
        .join(".git/refs/heads")
        .join(format!("{loser_branch}.lock"));
    std::fs::write(&branch_lock, b"").unwrap();

    // Attempt 1 trashes loser's registration and stage, then fails branch deletion
    // with a retryable error while keeping the durable slot record on disk.
    let first_err = supervisor
        .dispatch_mutation(
            1,
            slot_mutation("slot-lose", "open_agent_complete", '6', 1),
            lose_binding.clone(),
            None,
            publish_effect,
        )
        .await
        .unwrap_err();
    assert_eq!(first_err.code, "slot_branch_cleanup_unavailable");
    assert!(first_err.retryable);
    assert!(
        !lose_reg.exists(),
        "loser Git registration must be moved to trash before branch deletion"
    );
    assert!(
        !lose_stage.exists(),
        "loser staged checkout must be moved to trash before branch deletion"
    );
    let retained = SlotBinding::read(&supervisor.config, &lose_binding.slot)
        .unwrap()
        .expect("durable slot record must remain on disk while branch deletion is incomplete");
    assert!(retained.worktree_conflict_cleanup);
    assert_eq!(
        gate_test_slot_branches(&repo, "shared-retry"),
        vec![
            format!("refs/heads/{winner_branch}"),
            format!("refs/heads/{loser_branch}"),
        ],
        "loser branch must still be present before retry succeeds"
    );

    // Clear the ref lock and replay the exact same unsettled mutation.
    std::fs::remove_file(&branch_lock).unwrap();
    let replay_err = supervisor
        .dispatch_mutation(
            1,
            slot_mutation("slot-lose", "open_agent_complete", '6', 1),
            lose_binding.clone(),
            None,
            publish_effect,
        )
        .await
        .unwrap_err();
    assert_eq!(replay_err.code, "agent_slot_identity_changed");
    assert!(!replay_err.retryable);
    assert!(
        SlotBinding::read(&supervisor.config, &lose_binding.slot)
            .unwrap()
            .is_none(),
        "durable slot record must be removed only after branch deletion succeeds"
    );
    assert_eq!(
        gate_test_slot_branches(&repo, "shared-retry"),
        vec![format!("refs/heads/{winner_branch}")],
        "replay must delete the stranded loser branch while preserving the winner branch"
    );
    let published =
        crate::worktree::expected_path(&supervisor.config.home, "project", "shared-retry");
    win_binding
        .worktree_identity
        .unwrap()
        .require(&published)
        .unwrap();
    assert!(win_reg.is_dir());
    assert!(SlotBinding::read(&supervisor.config, &win_binding.slot)
        .unwrap()
        .is_some());

    drop(supervisor);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn startup_recovery_resumes_conflict_cleanup_after_either_trash_move() {
    use crate::supervisor::agent::receipts::SlotBinding;
    use crate::supervisor::indexed_tests::fixture::restart_after_ledger_release;
    use crate::workspace_source::trash::{atomic_move_to_trash, OwnedPath};
    use layer3_adapter::wire::v4::WorktreeTarget;

    let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
        "cma-gate-conflict-startup-recovery-{}",
        uuid::Uuid::new_v4()
    ));
    let supervisor = Supervisor::start(retained_config(&root), SupervisorBoundary::default())
        .await
        .unwrap();
    let repo = supervisor.config.home.join("project");
    init_gate_test_git_repo(&repo, "workspace");

    let target = WorktreeTarget {
        workspace: "project".into(),
        name: "shared-recover".into(),
    };
    let op_win = "7".repeat(64);
    let op_after_reg = "8".repeat(64);
    let op_after_stage = "9".repeat(64);
    let (win_binding, _win_stage, win_reg) =
        stage_gate_test_binding(&supervisor.config, &target, "slot-win", &op_win).await;
    let (mut mid_reg_binding, mid_reg_stage, mid_reg) =
        stage_gate_test_binding(&supervisor.config, &target, "slot-mid-reg", &op_after_reg).await;
    let (mut mid_stage_binding, mid_stage, mid_stage_reg) = stage_gate_test_binding(
        &supervisor.config,
        &target,
        "slot-mid-stage",
        &op_after_stage,
    )
    .await;

    let publish_effect: MutationExecutor<SlotBinding, serde_json::Value> =
        |supervisor, permit, _started, binding| {
            Box::pin(async move {
                match supervisor.publish_slot_worktree(permit, &binding).await? {
                    Ok(()) => Ok(Ok(serde_json::json!({"published": true}))),
                    Err(refusal) => Ok(Err(refusal)),
                }
            })
        };
    let win_res = supervisor
        .dispatch_mutation(
            1,
            slot_mutation("slot-win", "open_agent_complete", '7', 1),
            win_binding.clone(),
            None,
            publish_effect,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(win_res["published"], true);

    // Crash point 1: durable conflict-cleanup record persisted and Git registration
    // trashed, interrupted before trashing the staged checkout or deleting the branch.
    mid_reg_binding.worktree_conflict_cleanup = true;
    mid_reg_binding.write(&supervisor.config).unwrap();
    let owned_mid_reg = OwnedPath::capture(&supervisor.config.home, &mid_reg).unwrap();
    atomic_move_to_trash(&supervisor.config.home, &owned_mid_reg, &op_after_reg).unwrap();
    assert!(!mid_reg.exists() && mid_reg_stage.is_dir());

    // Crash point 2: both Git registration and staged checkout trashed, interrupted
    // before deleting the Git branch or removing the durable slot record.
    mid_stage_binding.worktree_conflict_cleanup = true;
    mid_stage_binding.write(&supervisor.config).unwrap();
    let owned_mid_stage_reg = OwnedPath::capture(&supervisor.config.home, &mid_stage_reg).unwrap();
    atomic_move_to_trash(
        &supervisor.config.home,
        &owned_mid_stage_reg,
        &op_after_stage,
    )
    .unwrap();
    let owned_mid_stage = OwnedPath::capture(&supervisor.config.home, &mid_stage).unwrap();
    atomic_move_to_trash(&supervisor.config.home, &owned_mid_stage, &op_after_stage).unwrap();
    assert!(!mid_stage_reg.exists() && !mid_stage.exists());

    let winner_branch = crate::worktree::slot_branch("shared-recover", &op_win);
    assert_eq!(
        gate_test_slot_branches(&repo, "shared-recover").len(),
        3,
        "both interrupted loser branches must still exist before startup recovery"
    );

    // Restart supervisor; startup recovery must finish both conflict cleanups cleanly.
    let supervisor = restart_after_ledger_release(supervisor).await;

    assert!(
        !mid_reg_stage.exists(),
        "startup recovery must trash remaining staged checkout after registration trash move"
    );
    assert!(
        SlotBinding::read(&supervisor.config, &mid_reg_binding.slot)
            .unwrap()
            .is_none(),
        "startup recovery must remove slot-mid-reg record after branch deletion"
    );
    assert!(
        SlotBinding::read(&supervisor.config, &mid_stage_binding.slot)
            .unwrap()
            .is_none(),
        "startup recovery must remove slot-mid-stage record after branch deletion"
    );
    assert_eq!(
        gate_test_slot_branches(&repo, "shared-recover"),
        vec![format!("refs/heads/{winner_branch}")],
        "startup recovery must delete both stranded loser branches while preserving winner"
    );
    let published =
        crate::worktree::expected_path(&supervisor.config.home, "project", "shared-recover");
    win_binding
        .worktree_identity
        .unwrap()
        .require(&published)
        .unwrap();
    assert!(win_reg.is_dir());
    assert!(SlotBinding::read(&supervisor.config, &win_binding.slot)
        .unwrap()
        .is_some());

    drop(supervisor);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn startup_recovery_defers_locked_conflict_branch_without_blocking_boot_or_unrelated_slots() {
    use crate::install::InstallIntent;
    use crate::supervisor::agent::receipts::SlotBinding;
    use crate::supervisor::indexed_tests::fixture::{
        restart_after_ledger_release, test_credential,
    };
    use crate::supervisor::mutation_fingerprint;
    use layer3_adapter::wire::v4::{
        AgentProcessPlan, AgentResourcePlan, OpenAgentCompletePayload, WorktreeTarget,
    };
    use layer3_adapter::wire::{RequestFrame, ResponseFrame};
    use layer3_adapter::AgentSlot;
    use std::collections::BTreeMap;

    let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
        "cma-gate-conflict-locked-boot-{}",
        uuid::Uuid::new_v4()
    ));
    let supervisor = Supervisor::start(retained_config(&root), SupervisorBoundary::default())
        .await
        .unwrap();
    supervisor
        .prepare_installation_for_test(&InstallIntent::new(
            "gate-conflict-locked-install",
            Vec::new(),
        ))
        .await
        .unwrap();
    let repo = supervisor.config.home.join("project");
    init_gate_test_git_repo(&repo, "workspace");

    let target = WorktreeTarget {
        workspace: "project".into(),
        name: "shared-locked".into(),
    };
    let op_win = "a".repeat(64);
    let op_locked = "b".repeat(64);
    let op_unlocked = "c".repeat(64);
    let (win_binding, _win_stage, win_reg) =
        stage_gate_test_binding(&supervisor.config, &target, "slot-win", &op_win).await;
    let (mut locked_binding, locked_stage, locked_reg) =
        stage_gate_test_binding(&supervisor.config, &target, "slot-locked", &op_locked).await;
    let (mut unlocked_binding, unlocked_stage, unlocked_reg) =
        stage_gate_test_binding(&supervisor.config, &target, "slot-unlocked", &op_unlocked).await;

    let publish_effect: MutationExecutor<SlotBinding, serde_json::Value> =
        |supervisor, permit, _started, binding| {
            Box::pin(async move {
                match supervisor.publish_slot_worktree(permit, &binding).await? {
                    Ok(()) => Ok(Ok(serde_json::json!({"published": true}))),
                    Err(refusal) => Ok(Err(refusal)),
                }
            })
        };
    let win_res = supervisor
        .dispatch_mutation(
            1,
            slot_mutation("slot-win", "open_agent_complete", 'a', 1),
            win_binding.clone(),
            None,
            publish_effect,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(win_res["published"], true);

    locked_binding.worktree_conflict_cleanup = true;
    locked_binding.write(&supervisor.config).unwrap();
    unlocked_binding.worktree_conflict_cleanup = true;
    unlocked_binding.write(&supervisor.config).unwrap();

    let winner_branch = crate::worktree::slot_branch("shared-locked", &op_win);
    let locked_branch = crate::worktree::slot_branch("shared-locked", &op_locked);
    let branch_lock = repo
        .join(".git/refs/heads")
        .join(format!("{locked_branch}.lock"));
    std::fs::write(&branch_lock, b"").unwrap();

    // (a) Sandbox boots cleanly despite the retained Git ref lock on a pending
    // conflict loser, and continues recovering other pending bindings.
    let supervisor = restart_after_ledger_release(supervisor).await;

    assert!(
        !unlocked_reg.exists() && !unlocked_stage.exists(),
        "startup recovery must continue isolating other pending conflict bindings"
    );
    assert!(
        SlotBinding::read(&supervisor.config, &unlocked_binding.slot)
            .unwrap()
            .is_none(),
        "startup recovery must finish other unlocked conflict bindings even when one is locked"
    );

    // (b) The locked loser's durable SlotBinding record (worktree_conflict_cleanup == true)
    // and locked Git branch remain pending on disk while its stage and registration are isolated.
    assert!(
        !locked_reg.exists() && !locked_stage.exists(),
        "startup recovery must isolate the locked loser's registration and stage"
    );
    let pending = SlotBinding::read(&supervisor.config, &locked_binding.slot)
        .unwrap()
        .expect("locked loser durable SlotBinding must remain pending on disk");
    assert!(pending.worktree_conflict_cleanup);
    assert!(supervisor
        .bridge(locked_binding.slot.as_str())
        .await
        .is_none());
    let mut expected_branches = vec![
        format!("refs/heads/{winner_branch}"),
        format!("refs/heads/{locked_branch}"),
    ];
    expected_branches.sort();
    assert_eq!(
        gate_test_slot_branches(&repo, "shared-locked"),
        expected_branches,
        "locked loser branch must remain pending while unlocked loser branch is deleted"
    );

    // (c) An unrelated slot in the same Sandbox opens and runs cleanly without being blocked,
    // and non-status Sandbox dispatch (which runs journal recovery) succeeds cleanly.
    supervisor
        .install_credential_for_test("gate-conflict-locked-cred", &test_credential())
        .await
        .unwrap();
    assert!(matches!(
        supervisor.dispatch(RequestFrame::Resources).await,
        ResponseFrame::Resources(_)
    ));

    let unrelated_slot = AgentSlot::new("slot-unrelated");
    let op_unrelated = "d".repeat(64);
    let open_payload = OpenAgentCompletePayload {
        rt_op_id: op_unrelated.clone(),
        resources: AgentResourcePlan {
            agent_id: unrelated_slot.clone(),
            worktree: WorktreeTarget {
                workspace: "project".into(),
                name: "unrelated".into(),
            },
            base: "HEAD".into(),
            files: Vec::new(),
            symlinks: Vec::new(),
            skills: Vec::new(),
        },
        launch: AgentProcessPlan {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                r#"
while IFS= read -r request; do
    case "$request" in
        *session/new*)
            mkdir -p "$HOME/sessions" || exit 16
            printf '%s\n' '{"payload":{"id":"conv-unrelated-1"}}' > "$HOME/sessions/retained.jsonl" || exit 17
            result='{"sessionId":"conv-unrelated-1"}' ;;
        *session/load*) result='{}' ;;
        *) result='{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}' ;;
    esac
    id=$(printf '%s\n' "$request" | sed -nE 's/.*"id":[[:space:]]*("[^"]*"|[0-9]+).*/\1/p')
    printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$result"
done
"#
                .into(),
            ],
            env: BTreeMap::new(),
        },
    };
    let open_mutation = Mutation {
        scope: MutationScope::AgentSlot {
            workspace: "workspace".into(),
            slot: unrelated_slot.as_str().to_owned(),
        },
        action: "open_agent_complete",
        rt_op_id: op_unrelated,
        originating_fence: 2,
        fingerprint: mutation_fingerprint(&open_payload).unwrap(),
        descendants: Descendants::Preserve,
        lifetime: MutationLifetime::Runtime {
            boot_id: supervisor.boot_id().to_owned(),
        },
        historical_workspace: Some("project".into()),
        historical_worktree: Some("unrelated".into()),
    };
    let opened = supervisor
        .dispatch_mutation(2, open_mutation, open_payload, None, |s, p, st, pl| {
            Box::pin(s.open_agent_complete_effect(p, st, pl))
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(opened.resources.agent_id, unrelated_slot);
    assert_eq!(opened.conversation_id.0, "conv-unrelated-1");
    assert!(
        supervisor.bridge(unrelated_slot.as_str()).await.is_some(),
        "unrelated slot must open and run cleanly while locked loser remains pending"
    );

    // (d) After removing the .lock, retrying recovery deletes the loser Git branch
    // and removes the durable SlotBinding record cleanly while preserving live slots.
    std::fs::remove_file(&branch_lock).unwrap();
    supervisor.recover_journals().await.unwrap();

    assert!(
        SlotBinding::read(&supervisor.config, &locked_binding.slot)
            .unwrap()
            .is_none(),
        "retrying recovery after lock removal must remove the durable conflict SlotBinding"
    );
    assert_eq!(
        gate_test_slot_branches(&repo, "shared-locked"),
        vec![format!("refs/heads/{winner_branch}")],
        "retrying recovery after lock removal must delete the stranded loser branch"
    );
    let published =
        crate::worktree::expected_path(&supervisor.config.home, "project", "shared-locked");
    win_binding
        .worktree_identity
        .unwrap()
        .require(&published)
        .unwrap();
    assert!(win_reg.is_dir());
    assert!(SlotBinding::read(&supervisor.config, &win_binding.slot)
        .unwrap()
        .is_some());
    assert!(SlotBinding::read(&supervisor.config, &unrelated_slot)
        .unwrap()
        .is_some());
    assert!(supervisor.bridge(unrelated_slot.as_str()).await.is_some());

    let entry = supervisor
        .agents
        .write()
        .await
        .remove(&unrelated_slot)
        .unwrap();
    entry.bridge.seal_slot_ingress().await;
    entry.bridge.wait_reaped().await.unwrap();
    drop(supervisor);
    std::fs::remove_dir_all(root).unwrap();
}

fn gate_hex_op(seed: u64) -> String {
    format!("{seed:064x}")
}

fn gate_scoped_slot_mutation(
    workspace_id: &str,
    repo_name: &str,
    slot: &str,
    action: &'static str,
    rt_op_id: String,
    fence: u64,
    fingerprint: [u8; 32],
) -> Mutation {
    Mutation {
        scope: MutationScope::AgentSlot {
            workspace: workspace_id.into(),
            slot: slot.into(),
        },
        action,
        rt_op_id,
        originating_fence: fence,
        fingerprint,
        descendants: Descendants::Preserve,
        lifetime: MutationLifetime::Home,
        historical_workspace: Some(repo_name.into()),
        historical_worktree: Some(slot.into()),
    }
}

fn gate_remove_workspace_mutation(
    workspace_id: &str,
    repo_name: &str,
    rt_op_id: String,
    fence: u64,
    fingerprint: [u8; 32],
) -> Mutation {
    Mutation {
        scope: MutationScope::Workspace {
            workspace: workspace_id.into(),
        },
        action: "remove_workspace",
        rt_op_id,
        originating_fence: fence,
        fingerprint,
        descendants: Descendants::Invalidate,
        lifetime: MutationLifetime::Home,
        historical_workspace: Some(repo_name.into()),
        historical_worktree: None,
    }
}

#[tokio::test]
async fn workspace_removal_accepts_conflict_cleaned_losers_and_rejects_unverified_slots() {
    use crate::install::InstallIntent;
    use crate::supervisor::agent::receipts::SlotBinding;
    use crate::supervisor::agent_validation::conflict_evidence::WorktreeConflictCleanupEvidence;
    use crate::supervisor::indexed_tests::fixture::test_credential;
    use crate::supervisor::mutation_fingerprint;
    use layer3_adapter::wire::v4::{PurgeAgentSlotPayload, RemoveWorkspacePayload, WorktreeTarget};
    use layer3_adapter::AgentSlot;

    let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
        "cma-gate-rm-conflict-evidence-{}",
        uuid::Uuid::new_v4()
    ));
    let supervisor = Supervisor::start(retained_config(&root), SupervisorBoundary::default())
        .await
        .unwrap();
    supervisor
        .prepare_installation_for_test(&InstallIntent::new("gate-rm-conflict-install", Vec::new()))
        .await
        .unwrap();
    supervisor
        .install_credential_for_test("gate-rm-conflict-cred", &test_credential())
        .await
        .unwrap();

    let publish_effect: MutationExecutor<SlotBinding, serde_json::Value> =
        |supervisor, permit, _started, binding| {
            Box::pin(async move {
                match supervisor.publish_slot_worktree(permit, &binding).await? {
                    Ok(()) => Ok(Ok(serde_json::json!({"published": true}))),
                    Err(refusal) => Ok(Err(refusal)),
                }
            })
        };

    // Part 1: Workspace removal listing purged winner + immediate conflict loser +
    // deferred .lock conflict loser finished during remove_workspace_effect (with NO
    // prior Purge receipt for either loser) must succeed cleanly.
    let repo = supervisor.config.home.join("project");
    init_gate_test_git_repo(&repo, "workspace");
    let target = WorktreeTarget {
        workspace: "project".into(),
        name: "shared-rm".into(),
    };
    let op_win = gate_hex_op(0x101);
    let op_imm = gate_hex_op(0x102);
    let op_def = gate_hex_op(0x103);
    let (win_binding, _, _) = stage_gate_test_binding_for_workspace(
        &supervisor.config,
        "workspace",
        &target,
        "slot-win",
        &op_win,
    )
    .await;
    let (imm_binding, _, _) = stage_gate_test_binding_for_workspace(
        &supervisor.config,
        "workspace",
        &target,
        "slot-lose-immediate",
        &op_imm,
    )
    .await;
    let (def_binding, _, _) = stage_gate_test_binding_for_workspace(
        &supervisor.config,
        "workspace",
        &target,
        "slot-lose-deferred",
        &op_def,
    )
    .await;

    let win_res = supervisor
        .dispatch_mutation(
            1,
            gate_scoped_slot_mutation(
                "workspace",
                "project",
                "slot-win",
                "open_agent_complete",
                op_win.clone(),
                1,
                [0x11; 32],
            ),
            win_binding.clone(),
            None,
            publish_effect,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(win_res["published"], true);

    // Immediate conflict cleanup: persists fenced evidence before removing SlotBinding.
    let imm_err = supervisor
        .dispatch_mutation(
            1,
            gate_scoped_slot_mutation(
                "workspace",
                "project",
                "slot-lose-immediate",
                "open_agent_complete",
                op_imm.clone(),
                1,
                [0x12; 32],
            ),
            imm_binding.clone(),
            None,
            publish_effect,
        )
        .await
        .unwrap_err();
    assert_eq!(imm_err.code, "agent_slot_identity_changed");
    assert!(!imm_err.retryable);
    assert!(SlotBinding::read(&supervisor.config, &imm_binding.slot)
        .unwrap()
        .is_none());
    let imm_evidence = WorktreeConflictCleanupEvidence::read(&supervisor.config, &imm_binding.slot)
        .unwrap()
        .expect("immediate conflict cleanup must persist durable fenced evidence");
    assert_eq!(imm_evidence.workspace_id, "workspace");
    assert_eq!(imm_evidence.operation, op_imm);
    assert_eq!(imm_evidence.fence.fenced_at, 1);

    // Deferred .lock conflict cleanup: keeps SlotBinding pending until lock clears.
    let def_branch = crate::worktree::slot_branch("shared-rm", &op_def);
    let def_lock = repo
        .join(".git/refs/heads")
        .join(format!("{def_branch}.lock"));
    std::fs::write(&def_lock, b"").unwrap();
    let def_err = supervisor
        .dispatch_mutation(
            1,
            gate_scoped_slot_mutation(
                "workspace",
                "project",
                "slot-lose-deferred",
                "open_agent_complete",
                op_def.clone(),
                1,
                [0x13; 32],
            ),
            def_binding.clone(),
            None,
            publish_effect,
        )
        .await
        .unwrap_err();
    assert_eq!(def_err.code, "slot_branch_cleanup_unavailable");
    assert!(def_err.retryable);
    assert!(
        SlotBinding::read(&supervisor.config, &def_binding.slot)
            .unwrap()
            .expect("deferred loser SlotBinding must remain pending")
            .worktree_conflict_cleanup
    );
    assert!(
        WorktreeConflictCleanupEvidence::read(&supervisor.config, &def_binding.slot)
            .unwrap()
            .is_none(),
        "evidence must not be written before branch deletion succeeds"
    );

    // Purge only the winner; neither loser has a PurgeAgentSlot receipt.
    let op_purge_win = gate_hex_op(0x104);
    let purge_win_payload = PurgeAgentSlotPayload {
        rt_op_id: op_purge_win.clone(),
        slot: win_binding.slot.clone(),
        worktree: Some(target.clone()),
    };
    let purge_win_receipt = supervisor
        .dispatch_mutation(
            2,
            gate_scoped_slot_mutation(
                "workspace",
                "project",
                "slot-win",
                "purge_agent_slot",
                op_purge_win.clone(),
                2,
                mutation_fingerprint(&purge_win_payload).unwrap(),
            ),
            purge_win_payload,
            None,
            |s, p, st, pl| Box::pin(s.purge_agent_slot_effect(p, st, pl)),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(purge_win_receipt.rt_op_id, op_purge_win);
    assert!(SlotBinding::read(&supervisor.config, &win_binding.slot)
        .unwrap()
        .is_none());

    // Clear the ref lock and remove the workspace listing winner + both losers.
    std::fs::remove_file(&def_lock).unwrap();
    let op_remove = gate_hex_op(0x105);
    let remove_payload = RemoveWorkspacePayload {
        rt_op_id: op_remove.clone(),
        workspace_id: "workspace".into(),
        name: "project".into(),
        agent_slots: vec![
            win_binding.slot.clone(),
            imm_binding.slot.clone(),
            def_binding.slot.clone(),
        ],
    };
    let remove_mutation = gate_remove_workspace_mutation(
        "workspace",
        "project",
        op_remove.clone(),
        3,
        mutation_fingerprint(&remove_payload).unwrap(),
    );
    let removed = supervisor
        .dispatch_mutation(
            3,
            remove_mutation.clone(),
            remove_payload.clone(),
            None,
            |s, p, st, pl| Box::pin(s.remove_workspace_effect(p, st, pl)),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(removed.rt_op_id, op_remove);
    assert_eq!(removed.workspace_id, "workspace");
    assert!(!repo.exists());
    assert!(SlotBinding::read(&supervisor.config, &def_binding.slot)
        .unwrap()
        .is_none());
    let def_evidence = WorktreeConflictCleanupEvidence::read(&supervisor.config, &def_binding.slot)
        .unwrap()
        .expect("deferred cleanup finished during workspace removal must persist evidence");
    assert_eq!(def_evidence.operation, op_def);

    // Settled replay of RemoveWorkspace remains idempotent, and recovery prunes
    // superseded evidence files cleanly without leaking across recreation.
    let replayed = supervisor
        .dispatch_mutation(3, remove_mutation, remove_payload, None, |s, p, st, pl| {
            Box::pin(s.remove_workspace_effect(p, st, pl))
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(replayed, removed);
    supervisor.recover_journals().await.unwrap();
    assert!(
        WorktreeConflictCleanupEvidence::read(&supervisor.config, &imm_binding.slot)
            .unwrap()
            .is_none()
    );
    assert!(
        WorktreeConflictCleanupEvidence::read(&supervisor.config, &def_binding.slot)
            .unwrap()
            .is_none()
    );

    // Part 2: Listing an unknown/unverified slot still fails closed with
    // workspace_removal_lineage_changed.
    let repo_fail = supervisor.config.home.join("project-fail");
    init_gate_test_git_repo(&repo_fail, "workspace-fail");
    let target_fail = WorktreeTarget {
        workspace: "project-fail".into(),
        name: "shared-fail".into(),
    };
    let op_win2 = gate_hex_op(0x111);
    let op_lose2 = gate_hex_op(0x112);
    let (win2, _, _) = stage_gate_test_binding_for_workspace(
        &supervisor.config,
        "workspace-fail",
        &target_fail,
        "slot-win-2",
        &op_win2,
    )
    .await;
    let (lose2, _, _) = stage_gate_test_binding_for_workspace(
        &supervisor.config,
        "workspace-fail",
        &target_fail,
        "slot-lose-2",
        &op_lose2,
    )
    .await;
    supervisor
        .dispatch_mutation(
            1,
            gate_scoped_slot_mutation(
                "workspace-fail",
                "project-fail",
                "slot-win-2",
                "open_agent_complete",
                op_win2,
                1,
                [0x21; 32],
            ),
            win2.clone(),
            None,
            publish_effect,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        supervisor
            .dispatch_mutation(
                1,
                gate_scoped_slot_mutation(
                    "workspace-fail",
                    "project-fail",
                    "slot-lose-2",
                    "open_agent_complete",
                    op_lose2,
                    1,
                    [0x22; 32],
                ),
                lose2.clone(),
                None,
                publish_effect,
            )
            .await
            .unwrap_err()
            .code,
        "agent_slot_identity_changed"
    );
    let op_purge_win2 = gate_hex_op(0x113);
    let purge_win2 = PurgeAgentSlotPayload {
        rt_op_id: op_purge_win2.clone(),
        slot: win2.slot.clone(),
        worktree: Some(target_fail),
    };
    supervisor
        .dispatch_mutation(
            2,
            gate_scoped_slot_mutation(
                "workspace-fail",
                "project-fail",
                "slot-win-2",
                "purge_agent_slot",
                op_purge_win2,
                2,
                mutation_fingerprint(&purge_win2).unwrap(),
            ),
            purge_win2,
            None,
            |s, p, st, pl| Box::pin(s.purge_agent_slot_effect(p, st, pl)),
        )
        .await
        .unwrap()
        .unwrap();
    let op_rm_unknown = gate_hex_op(0x114);
    let rm_unknown = RemoveWorkspacePayload {
        rt_op_id: op_rm_unknown.clone(),
        workspace_id: "workspace-fail".into(),
        name: "project-fail".into(),
        agent_slots: vec![win2.slot, lose2.slot, AgentSlot::new("slot-unknown")],
    };
    let unknown_err = supervisor
        .dispatch_mutation(
            3,
            gate_remove_workspace_mutation(
                "workspace-fail",
                "project-fail",
                op_rm_unknown,
                3,
                mutation_fingerprint(&rm_unknown).unwrap(),
            ),
            rm_unknown,
            None,
            |s, p, st, pl| Box::pin(s.remove_workspace_effect(p, st, pl)),
        )
        .await
        .unwrap_err();
    assert_eq!(unknown_err.code, "workspace_removal_lineage_changed");
    assert!(!unknown_err.retryable);
    assert!(repo_fail.is_dir());

    // Part 3: If the loser's Git branch reappears / is not actually gone, workspace
    // removal must still fail closed despite the persisted evidence file.
    let repo_branch = supervisor.config.home.join("project-branch");
    init_gate_test_git_repo(&repo_branch, "workspace-branch");
    let target_branch = WorktreeTarget {
        workspace: "project-branch".into(),
        name: "shared-branch".into(),
    };
    let op_win3 = gate_hex_op(0x121);
    let op_lose3 = gate_hex_op(0x122);
    let (win3, _, _) = stage_gate_test_binding_for_workspace(
        &supervisor.config,
        "workspace-branch",
        &target_branch,
        "slot-win-3",
        &op_win3,
    )
    .await;
    let (lose3, _, _) = stage_gate_test_binding_for_workspace(
        &supervisor.config,
        "workspace-branch",
        &target_branch,
        "slot-lose-3",
        &op_lose3,
    )
    .await;
    supervisor
        .dispatch_mutation(
            1,
            gate_scoped_slot_mutation(
                "workspace-branch",
                "project-branch",
                "slot-win-3",
                "open_agent_complete",
                op_win3,
                1,
                [0x31; 32],
            ),
            win3.clone(),
            None,
            publish_effect,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        supervisor
            .dispatch_mutation(
                1,
                gate_scoped_slot_mutation(
                    "workspace-branch",
                    "project-branch",
                    "slot-lose-3",
                    "open_agent_complete",
                    op_lose3.clone(),
                    1,
                    [0x32; 32],
                ),
                lose3.clone(),
                None,
                publish_effect,
            )
            .await
            .unwrap_err()
            .code,
        "agent_slot_identity_changed"
    );
    let op_purge_win3 = gate_hex_op(0x123);
    let purge_win3 = PurgeAgentSlotPayload {
        rt_op_id: op_purge_win3.clone(),
        slot: win3.slot.clone(),
        worktree: Some(target_branch),
    };
    supervisor
        .dispatch_mutation(
            2,
            gate_scoped_slot_mutation(
                "workspace-branch",
                "project-branch",
                "slot-win-3",
                "purge_agent_slot",
                op_purge_win3,
                2,
                mutation_fingerprint(&purge_win3).unwrap(),
            ),
            purge_win3,
            None,
            |s, p, st, pl| Box::pin(s.purge_agent_slot_effect(p, st, pl)),
        )
        .await
        .unwrap()
        .unwrap();
    let recreated_branch = crate::worktree::slot_branch("shared-branch", &op_lose3);
    let git_out = std::process::Command::new("git")
        .current_dir(&repo_branch)
        .args(["branch", &recreated_branch])
        .output()
        .unwrap();
    assert!(git_out.status.success(), "{git_out:?}");
    let op_rm_branch = gate_hex_op(0x124);
    let rm_branch = RemoveWorkspacePayload {
        rt_op_id: op_rm_branch.clone(),
        workspace_id: "workspace-branch".into(),
        name: "project-branch".into(),
        agent_slots: vec![win3.slot, lose3.slot],
    };
    let branch_err = supervisor
        .dispatch_mutation(
            3,
            gate_remove_workspace_mutation(
                "workspace-branch",
                "project-branch",
                op_rm_branch,
                3,
                mutation_fingerprint(&rm_branch).unwrap(),
            ),
            rm_branch,
            None,
            |s, p, st, pl| Box::pin(s.remove_workspace_effect(p, st, pl)),
        )
        .await
        .unwrap_err();
    assert_eq!(branch_err.code, "workspace_removal_lineage_changed");
    assert!(repo_branch.is_dir());

    drop(supervisor);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn purge_agent_slot_and_replay_succeed_for_conflict_cleaned_loser_without_touching_winner() {
    use crate::mutation_ledger::MutationOutcome;
    use crate::supervisor::agent::receipts::SlotBinding;
    use crate::supervisor::agent_validation::conflict_evidence::WorktreeConflictCleanupEvidence;
    use crate::supervisor::mutation_fingerprint;
    use layer3_adapter::wire::v4::{PurgeAgentSlotPayload, WorktreeTarget};
    use layer3_adapter::AgentSlot;

    let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
        "cma-gate-purge-conflict-replay-{}",
        uuid::Uuid::new_v4()
    ));
    let supervisor = Supervisor::start(retained_config(&root), SupervisorBoundary::default())
        .await
        .unwrap();
    let repo = supervisor.config.home.join("project");
    init_gate_test_git_repo(&repo, "workspace");

    let target = WorktreeTarget {
        workspace: "project".into(),
        name: "shared-purge".into(),
    };
    let op_win = gate_hex_op(0x201);
    let op_lose = gate_hex_op(0x202);
    let op_crash = gate_hex_op(0x205);
    let (win_binding, _win_stage, win_reg) =
        stage_gate_test_binding(&supervisor.config, &target, "slot-win", &op_win).await;
    let (lose_binding, lose_stage, lose_reg) =
        stage_gate_test_binding(&supervisor.config, &target, "slot-lose", &op_lose).await;
    let (crash_binding, crash_stage, crash_reg) =
        stage_gate_test_binding(&supervisor.config, &target, "slot-crash", &op_crash).await;

    let publish_effect: MutationExecutor<SlotBinding, serde_json::Value> =
        |supervisor, permit, _started, binding| {
            Box::pin(async move {
                match supervisor.publish_slot_worktree(permit, &binding).await? {
                    Ok(()) => Ok(Ok(serde_json::json!({"published": true}))),
                    Err(refusal) => Ok(Err(refusal)),
                }
            })
        };

    // Publish winner cleanly and place a sentinel inside its live checkout.
    let win_res = supervisor
        .dispatch_mutation(
            1,
            gate_scoped_slot_mutation(
                "workspace",
                "project",
                "slot-win",
                "open_agent_complete",
                op_win.clone(),
                1,
                [0x41; 32],
            ),
            win_binding.clone(),
            None,
            publish_effect,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(win_res["published"], true);
    let published =
        crate::worktree::expected_path(&supervisor.config.home, "project", "shared-purge");
    let winner_sentinel = published.join("winner-sentinel");
    std::fs::write(&winner_sentinel, b"winner-live").unwrap();

    // Loser hits target conflict, persists fenced evidence, and removes its SlotBinding.
    let lose_err = supervisor
        .dispatch_mutation(
            1,
            gate_scoped_slot_mutation(
                "workspace",
                "project",
                "slot-lose",
                "open_agent_complete",
                op_lose.clone(),
                1,
                [0x42; 32],
            ),
            lose_binding.clone(),
            None,
            publish_effect,
        )
        .await
        .unwrap_err();
    assert_eq!(lose_err.code, "agent_slot_identity_changed");
    assert!(!lose_stage.exists() && !lose_reg.exists());
    assert!(SlotBinding::read(&supervisor.config, &lose_binding.slot)
        .unwrap()
        .is_none());
    assert!(
        WorktreeConflictCleanupEvidence::read(&supervisor.config, &lose_binding.slot)
            .unwrap()
            .is_some()
    );

    // Purge loser while winner still occupies target checkout -> succeeds cleanly.
    let op_purge_1 = gate_hex_op(0x203);
    let purge_1_payload = PurgeAgentSlotPayload {
        rt_op_id: op_purge_1.clone(),
        slot: lose_binding.slot.clone(),
        worktree: Some(target.clone()),
    };
    let purge_1_mutation = gate_scoped_slot_mutation(
        "workspace",
        "project",
        "slot-lose",
        "purge_agent_slot",
        op_purge_1.clone(),
        2,
        mutation_fingerprint(&purge_1_payload).unwrap(),
    );
    for _ in 0..2 {
        let receipt = supervisor
            .dispatch_mutation(
                2,
                purge_1_mutation.clone(),
                purge_1_payload.clone(),
                None,
                |s, p, st, pl| Box::pin(s.purge_agent_slot_effect(p, st, pl)),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(receipt.rt_op_id, op_purge_1);
        assert_eq!(receipt.slot, lose_binding.slot);
    }

    // Exercise direct started=true replay of purge_agent_slot_effect (simulating
    // crash replay before finish_mutation commits) while winner still occupies path.
    let op_purge_2 = gate_hex_op(0x204);
    let purge_2_payload = PurgeAgentSlotPayload {
        rt_op_id: op_purge_2.clone(),
        slot: lose_binding.slot.clone(),
        worktree: Some(target.clone()),
    };
    let purge_2_mutation = gate_scoped_slot_mutation(
        "workspace",
        "project",
        "slot-lose",
        "purge_agent_slot",
        op_purge_2.clone(),
        3,
        mutation_fingerprint(&purge_2_payload).unwrap(),
    );
    let ledger = supervisor.mutations.mutation_ledger().unwrap();
    let permit = ledger
        .admit_mutation(3, purge_2_mutation)
        .await
        .unwrap()
        .unwrap();
    ledger.begin_mutation(&permit).await.unwrap().unwrap();
    for started in [false, true] {
        let receipt = supervisor
            .purge_agent_slot_effect(&permit, started, purge_2_payload.clone())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(receipt.rt_op_id, op_purge_2);
        assert_eq!(receipt.slot, lose_binding.slot);
    }
    ledger
        .finish_mutation(
            &permit,
            MutationOutcome::Completed {
                receipt: serde_json::json!({
                    "rt_op_id": op_purge_2,
                    "slot": lose_binding.slot,
                }),
            },
        )
        .await
        .unwrap()
        .unwrap();

    // Crash-safety check: if crash happened after persisting evidence and before
    // removing SlotBinding, purge finishes removing SlotBinding cleanly.
    let crash_branch = crate::worktree::slot_branch("shared-purge", &op_crash);
    let crash_lock = repo
        .join(".git/refs/heads")
        .join(format!("{crash_branch}.lock"));
    std::fs::write(&crash_lock, b"").unwrap();
    let crash_err = supervisor
        .dispatch_mutation(
            1,
            gate_scoped_slot_mutation(
                "workspace",
                "project",
                "slot-crash",
                "open_agent_complete",
                op_crash.clone(),
                1,
                [0x45; 32],
            ),
            crash_binding.clone(),
            None,
            publish_effect,
        )
        .await
        .unwrap_err();
    assert_eq!(crash_err.code, "slot_branch_cleanup_unavailable");
    assert!(!crash_stage.exists() && !crash_reg.exists());
    std::fs::remove_file(&crash_lock).unwrap();
    let pending_crash = SlotBinding::read(&supervisor.config, &crash_binding.slot)
        .unwrap()
        .unwrap();
    let pre_fence = ledger
        .read_conflict_cleanup_fence(
            pending_crash.workspace.clone(),
            pending_crash.slot.as_str().to_owned(),
            pending_crash.operation.clone(),
        )
        .await
        .unwrap();
    WorktreeConflictCleanupEvidence::from_binding(&supervisor.config, &pending_crash, pre_fence)
        .unwrap()
        .write(&supervisor.config)
        .unwrap();
    assert!(
        SlotBinding::read(&supervisor.config, &crash_binding.slot)
            .unwrap()
            .is_some(),
        "simulated crash point retains SlotBinding after persisting evidence"
    );
    let op_purge_crash = gate_hex_op(0x206);
    let purge_crash_payload = PurgeAgentSlotPayload {
        rt_op_id: op_purge_crash.clone(),
        slot: crash_binding.slot.clone(),
        worktree: Some(target.clone()),
    };
    let crash_receipt = supervisor
        .dispatch_mutation(
            2,
            gate_scoped_slot_mutation(
                "workspace",
                "project",
                "slot-crash",
                "purge_agent_slot",
                op_purge_crash.clone(),
                2,
                mutation_fingerprint(&purge_crash_payload).unwrap(),
            ),
            purge_crash_payload,
            None,
            |s, p, st, pl| Box::pin(s.purge_agent_slot_effect(p, st, pl)),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(crash_receipt.rt_op_id, op_purge_crash);
    assert!(SlotBinding::read(&supervisor.config, &crash_binding.slot)
        .unwrap()
        .is_none());
    assert!(
        WorktreeConflictCleanupEvidence::read(&supervisor.config, &crash_binding.slot)
            .unwrap()
            .is_some()
    );

    // An unrelated slot with NO conflict-cleanup evidence targeting the winner's
    // live checkout path must still be rejected.
    let op_unverified = gate_hex_op(0x207);
    let unverified_payload = PurgeAgentSlotPayload {
        rt_op_id: op_unverified.clone(),
        slot: AgentSlot::new("slot-unverified"),
        worktree: Some(target),
    };
    let unverified_err = supervisor
        .dispatch_mutation(
            1,
            gate_scoped_slot_mutation(
                "workspace",
                "project",
                "slot-unverified",
                "purge_agent_slot",
                op_unverified,
                1,
                mutation_fingerprint(&unverified_payload).unwrap(),
            ),
            unverified_payload,
            None,
            |s, p, st, pl| Box::pin(s.purge_agent_slot_effect(p, st, pl)),
        )
        .await
        .unwrap_err();
    assert_eq!(unverified_err.code, "agent_slot_identity_changed");

    // Winner's checkout, sentinel, branch, Git registration, and SlotBinding are
    // 100% untouched after all loser purge and replay calls.
    win_binding
        .worktree_identity
        .unwrap()
        .require(&published)
        .unwrap();
    assert_eq!(std::fs::read(&winner_sentinel).unwrap(), b"winner-live");
    assert!(win_reg.is_dir());
    assert_eq!(
        std::fs::read_to_string(win_reg.join("gitdir"))
            .unwrap()
            .trim_end(),
        published.join(".git").to_str().unwrap()
    );
    assert_eq!(
        std::fs::read_to_string(win_reg.join("locked"))
            .unwrap()
            .trim_end(),
        op_win
    );
    let winner_branch = crate::worktree::slot_branch("shared-purge", &op_win);
    assert_eq!(
        gate_test_slot_branches(&repo, "shared-purge"),
        vec![format!("refs/heads/{winner_branch}")]
    );
    let current_win = SlotBinding::read(&supervisor.config, &win_binding.slot)
        .unwrap()
        .expect("winner SlotBinding must remain intact");
    assert!(current_win.same_writer_lineage(&win_binding));

    drop(supervisor);
    std::fs::remove_dir_all(root).unwrap();
}

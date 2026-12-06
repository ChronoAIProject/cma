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

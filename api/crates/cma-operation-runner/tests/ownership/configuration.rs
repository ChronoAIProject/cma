use cma_operation_runner::agent_ownership::MaintenancePolicy;
use cma_operation_runner::configuration::{
    activate_manager, drain_manager_lifecycle, enable_legacy_receiver_containment,
    manager_confirmation_is_current, manager_failure_action, manager_ready_action,
    manager_registration_plan, observe_manager_failure, observe_manager_ready,
    prepare_manager_registration, register_configured_manager, register_manager_lifecycle,
    stop_manager_admission, wait_for_manager_failure, ManagerActivationPort, ManagerFailureAction,
    ManagerFailureObservation, ManagerReadyAction, ManagerReadyObservation,
    ManagerRegistrationPlan, ManagerState,
};
use std::sync::Mutex as Trace;
use tokio::{sync::Mutex, time::Instant};

#[test]
fn manager_state_starts_with_the_supplied_process_values() {
    use std::sync::atomic::Ordering;

    let confirmed = Instant::now();
    for serving in [false, true] {
        let state = ManagerState::<u64>::new(serving, confirmed);
        assert_eq!(state.is_ready(|| true), serving);
        assert_eq!(state.confirmation_sample(), confirmed);
        assert!(!state.failed_by_expiry());
        assert_eq!(state.retired_cursor.load(Ordering::Acquire), 0);
        assert_eq!(state.unconfirmed_cursor.load(Ordering::Acquire), 0);
        assert!(!*state.drain.try_lock().unwrap());
        assert!(state.drain_episode.get().is_none());
        assert_eq!(state.contained.pending(), 0);
        let sample_agent = cma_types::AgentId("agent-17".into());
        assert!(state
            .containment_times
            .lock()
            .unwrap()
            .timed_owner(&sample_agent)
            .is_none());
        assert!(state.lifecycle.get().is_none());
        assert!(state.supervisor.try_lock().unwrap().is_none());
        assert!(state.supervisor_outcome.get().is_none());
    }
}

#[test]
fn manager_state_keeps_admission_and_confirmation_order() {
    use std::{cell::RefCell, time::Duration};

    let confirmed = Instant::now();
    let later = confirmed + Duration::from_nanos(1);
    let state = ManagerState::new(false, confirmed);
    register_manager_lifecycle(&state.lifecycle, 17).unwrap();
    assert!(!state.confirmed_since(confirmed, || panic!("closed admission skips readiness")));

    state.mark_serving();
    assert!(!state.confirmed_since(confirmed, || false));
    assert!(state.confirmed_since(confirmed, || true));
    assert!(!state.confirmed_since(later, || true));
    state.confirm_ownership(later);
    assert!(state.confirmed_since(later, || true));

    let effects = RefCell::new(Vec::new());
    state.stop_admission(
        || {
            assert!(!state.is_ready(|| panic!("coordinator would see open admission")));
            effects.borrow_mut().push("stop coordinator");
        },
        |lifecycle| {
            assert_eq!(*lifecycle, 17);
            effects.borrow_mut().push("close lifecycle");
        },
    );
    assert_eq!(
        effects.into_inner(),
        ["stop coordinator", "close lifecycle"]
    );

    state.record_failure_expiry(true);
    assert!(state.failed_by_expiry());
    state.record_failure_expiry(false);
    assert!(!state.failed_by_expiry());
}

#[test]
fn manager_registration_preserves_both_containment_flags() {
    for (contains_failures, receiver_only, enable_legacy_receiver_containment) in [
        (false, false, false),
        (false, true, true),
        (true, false, false),
        (true, true, false),
    ] {
        assert_eq!(
            manager_registration_plan(contains_failures, receiver_only),
            ManagerRegistrationPlan {
                contains_failures,
                enable_legacy_receiver_containment,
            },
        );
    }
}

#[tokio::test]
async fn configured_registration_applies_containment_only_after_success() {
    use MaintenancePolicy::{ContainFailures, Legacy};

    for (contain_failures, receiver_only, policy, enables) in [
        (false, false, Legacy, false),
        (false, true, Legacy, true),
        (true, false, ContainFailures, false),
        (true, true, ContainFailures, false),
    ] {
        for registered in [false, true] {
            let trace = Trace::new(Vec::new());
            let outcome = register_configured_manager(
                contain_failures,
                receiver_only,
                |requested| {
                    let trace = &trace;
                    async move {
                        assert_eq!(requested, policy);
                        trace.lock().unwrap().push("register");
                        tokio::task::yield_now().await;
                        trace.lock().unwrap().push("registered");
                        registered.then_some(417).ok_or("registration failed")
                    }
                },
                |manager| {
                    assert_eq!(*manager, 417);
                    trace.lock().unwrap().push("observe coordinator");
                    enable_legacy_receiver_containment(policy == ContainFailures, || {
                        trace.lock().unwrap().push("enable");
                    });
                },
            )
            .await;
            assert_eq!(
                outcome,
                registered.then_some(417).ok_or("registration failed")
            );
            let expected: &[&str] = if registered && enables {
                &["register", "registered", "observe coordinator", "enable"]
            } else {
                &["register", "registered"]
            };
            assert_eq!(*trace.lock().unwrap(), expected);
        }
    }

    enable_legacy_receiver_containment(true, || {
        panic!("combined policy enabled legacy containment")
    });
}

#[test]
fn registration_requires_store_before_identity() {
    use std::cell::RefCell;

    for (store, identity, expected_reads, expected_error) in [
        (
            None,
            Some("manager-17"),
            &["store"][..],
            Some("ownership store is missing"),
        ),
        (
            Some(17),
            None,
            &["store", "identity"][..],
            Some("instance identity is missing"),
        ),
        (
            Some(17),
            Some("manager-17"),
            &["store", "identity"][..],
            None,
        ),
    ] {
        let reads = RefCell::new(Vec::new());
        let result = prepare_manager_registration(
            || {
                reads.borrow_mut().push("store");
                store
            },
            || {
                reads.borrow_mut().push("identity");
                identity
            },
            "relay.invalid:8443".into(),
            u32::MAX,
        );
        assert_eq!(reads.into_inner(), expected_reads);
        match expected_error {
            Some(error) => assert_eq!(result.unwrap_err(), error),
            None => {
                let (handle, member) = result.unwrap();
                assert_eq!(handle, 17);
                assert_eq!(member.instance_id, "manager-17");
                assert_eq!(member.relay_address, "relay.invalid:8443");
                assert_eq!(member.protocol, 1);
                assert_eq!(member.expires_at_ms, 0);
                assert!(!member.draining);
                assert_eq!(member.owned_agents, 0);
                assert_eq!(member.max_owned_agents, u32::MAX);
            }
        }
    }
}

#[tokio::test]
async fn drain_samples_time_only_with_a_registered_lifecycle() {
    use std::{cell::RefCell, time::Duration};

    let sampled = Instant::now();
    let missing = drain_manager_lifecycle(
        None::<u64>,
        sampled,
        || panic!("an absent lifecycle must skip the sample"),
        |_, _| async { panic!("an absent lifecycle must skip draining") },
    )
    .await;
    assert_eq!(
        missing,
        Err("Agent Manager lifecycle drain is missing".into())
    );

    for (deadline, expected_budget, result) in [
        (sampled - Duration::from_nanos(1), Duration::ZERO, Ok(())),
        (
            sampled + Duration::from_nanos(49),
            Duration::from_nanos(49),
            Err(String::from("original drain refusal")),
        ),
        (
            sampled + Duration::from_secs(9),
            Duration::from_secs(5),
            Ok(()),
        ),
    ] {
        let trace = RefCell::new(Vec::new());
        let actual = drain_manager_lifecycle(
            Some(17),
            deadline,
            || {
                trace.borrow_mut().push("clock");
                sampled
            },
            |lifecycle, budget| {
                assert_eq!(lifecycle, 17);
                assert_eq!(budget, expected_budget);
                trace.borrow_mut().push("drain");
                let result = result.clone();
                let trace = &trace;
                async move {
                    tokio::task::yield_now().await;
                    trace.borrow_mut().push("drained");
                    result
                }
            },
        )
        .await;
        assert_eq!(actual, result);
        assert_eq!(trace.into_inner(), ["clock", "drain", "drained"]);
    }
}

#[test]
fn lifecycle_registration_keeps_the_first_value() {
    let slot = std::sync::OnceLock::new();
    assert_eq!(register_manager_lifecycle(&slot, 17), Ok(()));
    assert_eq!(
        register_manager_lifecycle(&slot, 23),
        Err("Agent Manager lifecycle already registered"),
    );
    assert_eq!(slot.get(), Some(&17));
}

#[tokio::test(start_paused = true)]
async fn failure_poll_keeps_read_order_and_awaits_the_failure() {
    use std::{
        cell::{Cell, RefCell},
        time::Duration,
    };
    use tokio::sync::watch;

    let (_sender, watch) = watch::channel(false);
    let trace = RefCell::new(Vec::new());
    let reads = Cell::new(0);
    let start = Instant::now();
    wait_for_manager_failure(
        watch,
        || {
            trace.borrow_mut().push("ready");
            reads.set(reads.get() + 1);
            reads.get() == 1
        },
        || {
            trace.borrow_mut().push("draining");
            false
        },
        || async {
            trace.borrow_mut().push("fail");
            tokio::task::yield_now().await;
            trace.borrow_mut().push("failed");
        },
    )
    .await;
    assert_eq!(
        trace.into_inner(),
        ["ready", "ready", "draining", "fail", "failed"]
    );
    assert_eq!(Instant::now().duration_since(start), Duration::from_secs(1));

    let (sender, watch) = watch::channel(false);
    let trace = RefCell::new(Vec::new());
    wait_for_manager_failure(
        watch,
        || {
            trace.borrow_mut().push("ready");
            false
        },
        || {
            trace.borrow_mut().push("draining");
            sender.send(true).unwrap();
            true
        },
        || async { panic!("a draining coordinator must not issue failure") },
    )
    .await;
    assert_eq!(trace.into_inner(), ["ready", "draining"]);
    assert_eq!(Instant::now().duration_since(start), Duration::from_secs(1));
}

#[test]
fn admission_shutdown_reads_lifecycle_after_stopping_coordinator() {
    use std::cell::RefCell;

    let no_lifecycle = [("serving", 0), ("coordinator", 0), ("lookup", 0)];
    let with_lifecycle = [
        ("serving", 0),
        ("coordinator", 0),
        ("lookup", 0),
        ("close", 17),
    ];
    for (registered, expected) in [(false, &no_lifecycle[..]), (true, &with_lifecycle[..])] {
        let trace = RefCell::new(Vec::new());
        let lifecycle = RefCell::new(None);
        stop_manager_admission(
            || trace.borrow_mut().push(("serving", 0)),
            || {
                trace.borrow_mut().push(("coordinator", 0));
                *lifecycle.borrow_mut() = registered.then_some(17);
            },
            || {
                trace.borrow_mut().push(("lookup", 0));
                *lifecycle.borrow()
            },
            |subject| trace.borrow_mut().push(("close", subject)),
        );
        assert_eq!(trace.into_inner(), expected);
    }
}

#[test]
fn manager_ready_and_failure_keep_the_observation_order() {
    assert!(!observe_manager_ready(false, || panic!(
        "closed admission must skip readiness"
    )));
    assert!(!observe_manager_failure(true, || panic!(
        "ready coordinator must skip drain read"
    )));
    let mut reads = Vec::new();
    assert!(!observe_manager_ready(true, || {
        reads.push("coordinator");
        false
    }));
    assert!(!observe_manager_failure(false, || {
        reads.push("draining");
        true
    }));
    assert!(observe_manager_failure(false, || {
        reads.push("not_draining");
        false
    }));
    assert_eq!(reads, ["coordinator", "draining", "not_draining"]);

    for (observation, action) in [
        (
            ManagerReadyObservation::Serving(false),
            ManagerReadyAction::NotReady,
        ),
        (
            ManagerReadyObservation::Serving(true),
            ManagerReadyAction::ReadCoordinator,
        ),
        (
            ManagerReadyObservation::Coordinator(false),
            ManagerReadyAction::NotReady,
        ),
        (
            ManagerReadyObservation::Coordinator(true),
            ManagerReadyAction::Ready,
        ),
    ] {
        assert_eq!(manager_ready_action(observation), action);
    }
    assert!(manager_confirmation_is_current(0));
    assert!(!manager_confirmation_is_current(1));
    assert!(!manager_confirmation_is_current(u128::MAX));
    for (observation, action) in [
        (
            ManagerFailureObservation::Ready(false),
            ManagerFailureAction::ReadDraining,
        ),
        (
            ManagerFailureObservation::Ready(true),
            ManagerFailureAction::Wait,
        ),
        (
            ManagerFailureObservation::Draining(false),
            ManagerFailureAction::Fail,
        ),
        (
            ManagerFailureObservation::Draining(true),
            ManagerFailureAction::Wait,
        ),
    ] {
        assert_eq!(manager_failure_action(observation), action);
    }
}

struct ActivationRecorder {
    lifecycle: bool,
    registered: bool,
    ready: bool,
    started: Instant,
    supervisor: Mutex<Option<usize>>,
    trace: Trace<Vec<&'static str>>,
}

impl ActivationRecorder {
    fn locked(&self, effect: &'static str) {
        assert!(
            self.supervisor.try_lock().is_err(),
            "slot unlocked for {effect}"
        );
        self.trace.lock().unwrap().push(effect);
    }
}

impl ManagerActivationPort for ActivationRecorder {
    type Supervisor = usize;

    fn lifecycle_registered(&self) -> bool {
        assert!(self.supervisor.try_lock().is_ok());
        self.trace.lock().unwrap().push("lifecycle");
        self.lifecycle
    }

    fn supervisor(&self) -> &Mutex<Option<Self::Supervisor>> {
        self.trace.lock().unwrap().push("supervisor");
        &self.supervisor
    }

    fn sample_activation_clock(&self) -> Instant {
        self.locked("clock");
        self.started
    }

    async fn register_membership(&self) -> bool {
        self.locked("register");
        tokio::task::yield_now().await;
        self.locked("registered");
        self.registered
    }

    fn coordinator_ready(&self) -> bool {
        self.locked("ready");
        self.ready
    }

    fn spawn_supervisor(&self) -> Self::Supervisor {
        self.locked("spawn");
        11
    }

    fn confirm_ownership(&self, started: Instant) {
        self.locked("confirm");
        assert_eq!(started, self.started);
    }

    fn mark_serving(&self) {
        self.locked("publish");
    }
}

#[tokio::test]
async fn activation_checks_the_live_membership_before_publishing() {
    async fn check(
        lifecycle: bool,
        registered: bool,
        ready: bool,
        supervisor: Option<usize>,
        result: Result<(), &str>,
        trace: &[&str],
        retained: Option<usize>,
    ) {
        let port = ActivationRecorder {
            lifecycle,
            registered,
            ready,
            started: Instant::now(),
            supervisor: Mutex::new(supervisor),
            trace: Trace::new(Vec::new()),
        };
        assert_eq!(activate_manager(&port).await, result);
        assert_eq!(*port.trace.lock().unwrap(), trace);
        assert_eq!(*port.supervisor.lock().await, retained);
    }

    check(
        false,
        true,
        true,
        None,
        Err("Agent Manager lifecycle drain is missing"),
        &["lifecycle"],
        None,
    )
    .await;
    check(
        true,
        false,
        true,
        None,
        Err("Agent Manager membership registration failed"),
        &["lifecycle", "supervisor", "clock", "register", "registered"],
        None,
    )
    .await;
    check(
        true,
        true,
        false,
        None,
        Err("Agent Manager membership expired during startup"),
        &[
            "lifecycle",
            "supervisor",
            "clock",
            "register",
            "registered",
            "ready",
        ],
        None,
    )
    .await;
    check(
        true,
        true,
        true,
        None,
        Ok(()),
        &[
            "lifecycle",
            "supervisor",
            "clock",
            "register",
            "registered",
            "ready",
            "spawn",
            "confirm",
            "publish",
        ],
        Some(11),
    )
    .await;
    check(
        true,
        true,
        true,
        Some(17),
        Ok(()),
        &[
            "lifecycle",
            "supervisor",
            "clock",
            "register",
            "registered",
            "ready",
            "confirm",
            "publish",
        ],
        Some(17),
    )
    .await;
}

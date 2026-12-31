use cma_operation_runner::configuration::{
    activate_manager, manager_confirmation_is_current, manager_failure_action,
    manager_ready_action, manager_registration_plan, observe_manager_failure,
    observe_manager_ready, ManagerActivationPort, ManagerFailureAction, ManagerFailureObservation,
    ManagerReadyAction, ManagerReadyObservation, ManagerRegistrationPlan,
};
use std::sync::Mutex as Trace;
use tokio::{sync::Mutex, time::Instant};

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

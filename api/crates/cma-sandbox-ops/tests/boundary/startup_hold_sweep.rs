use cma_sandbox_ops::agent_worker::{
    startup_hold_rules::{count_closed_holds, hold_wake_deadline, ProbeDeadline, ProbeDeadlines},
    startup_holds::{Admission, Binding, StartupHolds},
};
use layer2_core::{sandbox::Sandbox, AgentId, SandboxId};
use layer3_adapter::{
    AdapterError, RuntimeHandle, RuntimeStartupFailure, RuntimeStartupFailureClass,
    RuntimeStartupProbe,
};
use metrics::{
    Counter, Gauge, GaugeFn, Histogram, Key, KeyName, Metadata, Recorder, SharedString, Unit,
};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::time::Instant;

fn seed(holds: &StartupHolds, name: &str, at: Instant, wake: Instant) -> Sandbox {
    let (mut sandbox, _) = super::runtime_authority_fixture();
    sandbox.id = SandboxId(name.into());
    let runtime = sandbox.runtime.as_ref().unwrap();
    let probe = RuntimeStartupProbe {
        runtime: RuntimeHandle::new(&runtime.runtime_id),
        sandbox_id: name.into(),
        generation: runtime.provision_generation.unwrap(),
        next_probe_at: wake,
    };
    let failure = RuntimeStartupFailure::new(RuntimeStartupFailureClass::ExitedBeforeServing, 3);
    let result: Result<(), _> = Err(AdapterError::RuntimeStartupHold(failure.with_probe(probe)));
    holds.observe(&sandbox, at, &result, at);
    sandbox
}

#[tokio::test(start_paused = true)]
async fn refresh_uses_deadline_order_and_the_eight_entry_cap() {
    let holds = StartupHolds::default();
    let now = Instant::now();
    let wake = now + Duration::from_secs(30);
    let older = seed(&holds, "older", now, wake);
    let newer = now + Duration::from_secs(1);
    for n in (0..10).rev() {
        seed(&holds, &format!("fixture-{n}"), newer, wake);
    }
    assert!(holds
        .refresh_candidates(now + Duration::from_secs(4))
        .is_empty());
    let batch = holds.refresh_candidates(newer + Duration::from_secs(5));
    let expected = std::iter::once(older.id)
        .chain((0..7).map(|n| SandboxId(format!("fixture-{n}"))))
        .collect::<Vec<_>>();
    assert_eq!(
        batch.into_iter().map(|row| row.id).collect::<Vec<_>>(),
        expected
    );
    let rest = holds.refresh_candidates(newer + Duration::from_secs(5));
    assert_eq!(
        rest.into_iter().map(|row| row.id).collect::<Vec<_>>(),
        (7..10)
            .map(|n| SandboxId(format!("fixture-{n}")))
            .collect::<Vec<_>>()
    );
}

#[tokio::test(start_paused = true)]
async fn discovery_uses_earliest_unreserved_due_wake() {
    let holds = StartupHolds::default();
    let now = Instant::now();
    let early = now + Duration::from_secs(3);
    let late = now + Duration::from_secs(4);
    let later = seed(&holds, "a-later", now, late);
    let first = seed(&holds, "b-first", now, early);
    let tie = seed(&holds, "c-tie", now, early);
    assert_eq!(holds.next_probe(), Some(early));
    assert!(holds
        .discovery(early - Duration::from_nanos(1), 2)
        .probe
        .is_none());
    let page = holds.discovery(early, 2);
    assert_eq!(page.probe, Some(first.id.clone()));
    assert_eq!(page.excluded.len(), 3);
    assert!(page.excluded.contains(&later.id));
    let agent = AgentId("fixture-agent".into());
    let Admission::Probe(permit) = holds.admit_startup(
        &first.id,
        &agent,
        Binding::current(&first),
        None,
        early,
        true,
    ) else {
        panic!("the first due hold must reserve a probe");
    };
    let page = holds.discovery(early, 2);
    assert_eq!(page.probe, Some(tie.id.clone()));
    assert!(page.excluded.contains(&first.id));
    assert_eq!(holds.next_probe(), Some(late));
    holds.observe(&later, late, &Ok::<_, AdapterError>(()), late);
    assert!(!holds.discovery(late, 2).excluded.contains(&later.id));
    drop(permit);
}

#[tokio::test(start_paused = true)]
async fn discovery_excludes_reserved_closed_holds_but_not_resuming_holds() {
    let holds = StartupHolds::default();
    let at = Instant::now();
    let closed = seed(&holds, "a-closed", at, at);
    let resuming = seed(&holds, "b-resuming", at, at);
    let agent = AgentId("fixture-agent".into());
    let Admission::Probe(permit) = holds.admit_startup(
        &closed.id,
        &agent,
        Binding::current(&closed),
        None,
        at,
        true,
    ) else {
        panic!("the Closed entry must retain a live probe permit");
    };
    holds.observe(&resuming, at, &Ok::<_, AdapterError>(()), at);

    assert_eq!(holds.next_probe(), None);
    let discovery = holds.discovery(at, 2);
    assert_eq!(discovery.probe, None);
    assert_eq!(
        discovery.excluded.into_iter().collect::<Vec<_>>(),
        [closed.id]
    );
    drop(permit);
}

#[derive(Default)]
struct StartupGauge(Arc<Mutex<Vec<f64>>>);

impl GaugeFn for StartupGauge {
    fn increment(&self, _: f64) {
        panic!("startup hold observations set an absolute count");
    }

    fn decrement(&self, _: f64) {
        panic!("startup hold observations set an absolute count");
    }

    fn set(&self, value: f64) {
        self.0.lock().unwrap().push(value);
    }
}

impl Recorder for StartupGauge {
    fn describe_counter(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}
    fn describe_gauge(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}
    fn describe_histogram(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}

    fn register_counter(&self, _: &Key, _: &Metadata<'_>) -> Counter {
        Counter::noop()
    }

    fn register_gauge(&self, key: &Key, _: &Metadata<'_>) -> Gauge {
        assert_eq!(key.name(), "cma_agent_runtime_startup_holds_active");
        Gauge::from_arc(Arc::new(Self(Arc::clone(&self.0))))
    }

    fn register_histogram(&self, _: &Key, _: &Metadata<'_>) -> Histogram {
        Histogram::noop()
    }
}

#[test]
fn wake_and_closed_count_follow_entry_state() {
    assert_eq!(count_closed_holds(&[true, false, true]), 2);
    assert_eq!(count_closed_holds(&[]), 0);
    assert_eq!(hold_wake_deadline(ProbeDeadlines::Resuming), None);
    let closed = |permit, probe, reselect, search| {
        hold_wake_deadline(ProbeDeadlines::Closed {
            permit,
            probe,
            reselect,
            search,
        })
    };
    assert_eq!(closed(Some(7), 1, 2, 3), None);
    assert_eq!(closed(None, 3, 2, 1), Some(ProbeDeadline::Probe));
    assert_eq!(closed(None, 2, 3, 1), Some(ProbeDeadline::Reselect));
    assert_eq!(closed(None, 2, 1, 3), Some(ProbeDeadline::Search));
    assert_eq!(closed(None, 3, 3, 3), Some(ProbeDeadline::Search));

    let recorder = StartupGauge::default();
    metrics::with_local_recorder(&recorder, || {
        let holds = StartupHolds::default();
        let now = Instant::now();
        let first = seed(&holds, "first", now, now);
        seed(&holds, "second", now, now);
        let agent = AgentId("fixture-agent".into());
        let Admission::Probe(permit) =
            holds.admit_startup(&first.id, &agent, Binding::current(&first), None, now, true)
        else {
            panic!("the Closed hold must reserve its due probe");
        };
        holds.observe(&first, now, &Ok::<_, AdapterError>(()), now);
        drop(permit);
        assert_eq!(*recorder.0.lock().unwrap(), vec![1.0, 2.0, 1.0]);
    });
}

#[tokio::test(start_paused = true)]
async fn startup_hold_admission_checks_the_original_deadline_and_parent() {
    use cma_sandbox_ops::agent_worker::startup_hold_work::startup_hold_admission;
    use layer2_core::sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind},
        store::{SandboxStoreError, StartupWorkFilter},
        AgentStatus,
    };
    use std::{cell::RefCell, future::Ready, time::SystemTime};

    let holds = StartupHolds::default();
    let tick = Instant::now();
    let parent = seed(&holds, "held-sandbox", tick, tick + Duration::from_secs(5));
    let mut agent = super::skill_cases::fixture_agent();
    agent.sandbox_id = parent.id.clone();
    agent.status = AgentStatus::Starting;
    let mut lease = ActiveOpLease::successor(
        None,
        "startup-op".into(),
        MajorOpKind::StartAgent,
        "unclaimed".into(),
        0,
    )
    .unwrap();
    lease.deadline_at_ms = 500;
    agent.hydrate_operation_lease(Some(lease));
    assert!(StartupWorkFilter::can_hold(&agent));

    let id = agent.id.clone();
    let calls = RefCell::new(Vec::new());
    let read_agent = || async {
        calls.borrow_mut().push("agent");
        Ok(Some(agent.clone()))
    };
    let read_sandbox = |read_id: SandboxId| {
        calls.borrow_mut().push("sandbox");
        assert_eq!(read_id, parent.id);
        std::future::ready(Ok(Some(parent.clone())))
    };
    let before = SystemTime::UNIX_EPOCH + Duration::from_millis(499);
    let equal = SystemTime::UNIX_EPOCH + Duration::from_millis(500);

    assert!(matches!(
        startup_hold_admission(None, &id, before, read_agent(), read_sandbox).await,
        Admission::Proceed
    ));
    assert!(calls.borrow().is_empty());
    assert!(matches!(
        startup_hold_admission(Some(&holds), &id, equal, read_agent(), read_sandbox).await,
        Admission::Proceed
    ));
    assert_eq!(&*calls.borrow(), &["agent"]);
    calls.borrow_mut().clear();
    assert!(matches!(
        startup_hold_admission(Some(&holds), &id, before, read_agent(), read_sandbox).await,
        Admission::Hold
    ));
    assert_eq!(&*calls.borrow(), &["agent", "sandbox"]);
    assert!(matches!(
        startup_hold_admission(
            Some(&holds),
            &id,
            before,
            std::future::ready(Ok(None)),
            |_| -> Ready<Result<Option<Sandbox>, SandboxStoreError>> {
                panic!("missing Agent must leave the Sandbox read lazy");
            }
        )
        .await,
        Admission::Proceed
    ));
    assert!(matches!(
        startup_hold_admission(Some(&holds), &id, before, read_agent(), |_| {
            std::future::ready(Err(SandboxStoreError::Unavailable(
                "recorded failure".into(),
            )))
        })
        .await,
        Admission::Proceed
    ));

    let started = Instant::now();
    assert!(matches!(
        startup_hold_admission(
            Some(&holds),
            &id,
            before,
            async {
                tokio::time::sleep(Duration::from_millis(100)).await;
                Ok(Some(agent))
            },
            |_| async {
                tokio::time::sleep(Duration::from_millis(51)).await;
                Ok(Some(parent))
            },
        )
        .await,
        Admission::Proceed
    ));
    assert_eq!(started.elapsed(), Duration::from_millis(150));
}

#[tokio::test(start_paused = true)]
async fn refresh_observes_original_parent_before_returning_discovery() {
    use cma_sandbox_ops::agent_worker::startup_hold_work::startup_hold_discovery;
    use layer2_core::sandbox::store::SandboxStoreError;
    use std::{cell::RefCell, future::Ready};

    let holds = StartupHolds::default();
    let now = Instant::now();
    let mut parent = seed(
        &holds,
        "changing-sandbox",
        now,
        now + Duration::from_secs(30),
    );
    let id = parent.id.clone();
    let called = RefCell::new(Vec::new());
    let absent = startup_hold_discovery(
        Some(&StartupHolds::default()),
        2,
        |_| -> Ready<Result<Option<Sandbox>, SandboxStoreError>> {
            panic!("an empty cache must leave the Store read lazy");
        },
    )
    .await;
    assert!(absent.is_none());

    tokio::time::advance(Duration::from_secs(5)).await;
    parent.runtime.as_mut().unwrap().boot_id = Some("successor-boot".into());
    let discovery = startup_hold_discovery(Some(&holds), 2, |read_id| {
        called.borrow_mut().push(read_id);
        std::future::ready(Ok(Some(parent.clone())))
    })
    .await
    .unwrap();
    assert_eq!(called.into_inner(), [id]);
    assert!(discovery.excluded.is_empty());
    assert!(discovery.probe.is_none());
}

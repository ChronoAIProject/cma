//! One real native HTTP pool serves startup and receiver ownership.
use super::*;
use crate::agent_sandbox::{RuntimeCapacityAuthority, RuntimePermit, RuntimePermitKind};
use crate::hosted::{HostedControlTransport, HostedMutation, HostedMutationReceipt};
use crate::owner_protocol::{
    scope, test_support::TestAuthority, OwnerAcknowledgement, OwnerChallenge, OwnerConfirmation,
    OwnershipFailure, OwnershipPhase, TransportOwner,
};
use crate::wire::v4::{OpenAgentCompleteRequest, OPEN_AGENT_COMPLETE_PATH};
use native_pool::telemetry::{Event, Gauge, Observer, Pool};
use std::collections::BTreeSet;
use std::future::{poll_fn, Future};
use tokio::time::{timeout, Instant};

const REQUEST_LIMIT: usize = 32;
const SESSION_LIMIT: usize = 16;
const WAITERS: usize = 40;
const DEADLINE: Duration = Duration::from_secs(3);

tokio::task_local! {
    static STARTUP: usize;
    static OWNERSHIP_PROBE: ();
}

#[derive(Default)]
pub(super) struct Wire {
    exchanges: StdMutex<Exchanges>,
    lose_confirmation: bool,
}

#[derive(Default, Debug)]
struct Exchanges {
    challenges: Vec<(TransportOwner, String, Instant)>,
    confirmations: Vec<(TransportOwner, Instant)>,
    acknowledgements: usize,
}

impl Wire {
    pub(super) fn observe(&self, request: &str, response: &str) -> bool {
        let (headers, payload) = request.split_once("\r\n\r\n").unwrap();
        let route = headers.lines().next().unwrap();
        let mut wire = self.exchanges.lock().unwrap();
        if route.contains("/challenge ") {
            let owner = serde_json::from_str(payload).unwrap();
            let challenge: OwnerChallenge = serde_json::from_str(response).unwrap();
            wire.challenges
                .push((owner, challenge.nonce, Instant::now()));
        } else if route.contains("/confirm ") {
            let confirmation: OwnerConfirmation = serde_json::from_str(payload).unwrap();
            let acknowledgement: OwnerAcknowledgement = serde_json::from_str(response).unwrap();
            let (owner, nonce, _) = wire.challenges.last().expect("received a real challenge");
            assert_eq!(&confirmation.owner, owner);
            assert_eq!(&confirmation.nonce, nonce);
            assert_eq!(acknowledgement.owner, confirmation.owner);
            wire.confirmations
                .push((confirmation.owner, Instant::now()));
            if self.lose_confirmation {
                return true;
            }
            wire.acknowledgements += 1;
        }
        false
    }
}

#[derive(Default)]
struct PoolObserver {
    reached: StdMutex<BTreeMap<usize, bool>>,
    changed: tokio::sync::Notify,
    waiting: StdMutex<i64>,
    slots: StdMutex<(i64, i64)>,
}

impl PoolObserver {
    fn report(&self, id: usize, checked_out_wait: bool) {
        let mut reached = self.reached.lock().unwrap();
        if let std::collections::btree_map::Entry::Vacant(entry) = reached.entry(id) {
            entry.insert(checked_out_wait);
            self.changed.notify_one();
        }
    }

    async fn barrier(&self) -> (usize, usize) {
        timeout(Duration::from_secs(2), async {
            loop {
                let changed = self.changed.notified();
                {
                    let reached = self.reached.lock().unwrap();
                    if reached.len() == WAITERS {
                        let waiting = reached.values().filter(|waiting| **waiting).count();
                        return (waiting, WAITERS - waiting);
                    }
                }
                changed.await;
            }
        })
        .await
        .unwrap_or_else(|_| {
            panic!(
                "startup arrival watchdog: {:?}",
                self.reached.lock().unwrap()
            )
        })
    }
}

impl Observer for PoolObserver {
    fn record(&self, event: Event) {
        match event {
            Event::Gauge(Gauge::Waiting, delta) => {
                *self.waiting.lock().unwrap() += delta;
                if delta == 1 {
                    let _ = STARTUP.try_with(|id| self.report(*id, true));
                }
            }
            Event::Gauge(Gauge::Slots, delta) => {
                let mut slots = self.slots.lock().unwrap();
                slots.0 += delta;
                slots.1 = slots.1.max(slots.0);
                assert!((0..=SESSION_LIMIT as i64).contains(&slots.0));
            }
            _ => {}
        }
    }
}

#[path = "native_slot_admission_metrics.rs"]
mod request_metrics;
use request_metrics::RequestMetrics;

struct Harness {
    fixture: Fixture,
    pool: Arc<PoolObserver>,
    requests: RequestMetrics,
}

impl Harness {
    async fn start(lose_confirmation: bool) -> Self {
        let requests = RequestMetrics::default();
        let fixture = requests
            .measure(Fixture::start(
                Mode::Persistent,
                NativeRuntimeTransport::KubernetesExec,
            ))
            .await;
        fixture
            .transport
            .bind_native_runtime(&handle(), "sandbox-one", &"a".repeat(64))
            .await
            .unwrap();
        assert!(fixture
            .state
            .slot_admission_wire
            .set(Wire {
                lose_confirmation,
                ..Wire::default()
            })
            .is_ok());
        let pool = Arc::new(PoolObserver::default());
        let config = fixture.transport.runtime_capacity.config();
        assert_eq!(config.request_limit, REQUEST_LIMIT);
        assert_eq!(native_pool::MAX_HTTP_SESSIONS, SESSION_LIMIT);
        fixture.transport.state.lock().await.native_http_telemetry =
            Some(Pool::new(pool.clone(), config.native_http_session_reserve));
        eprintln!(
            "caps requests={} sessions={} continuity_reserve={}",
            config.request_limit,
            native_pool::MAX_HTTP_SESSIONS,
            config.request_reserve
        );
        Self {
            fixture,
            pool,
            requests,
        }
    }

    fn capacity(&self) -> &Arc<RuntimeCapacityAuthority> {
        &self.fixture.transport.runtime_capacity
    }

    fn wire(&self) -> std::sync::MutexGuard<'_, Exchanges> {
        self.fixture
            .state
            .slot_admission_wire
            .get()
            .unwrap()
            .exchanges
            .lock()
            .unwrap()
    }

    async fn probe(&self, authority: Arc<TestAuthority>) -> (bool, Instant, Instant) {
        let endpoint = self.fixture.endpoint().await;
        let now = Instant::now();
        let lease = self
            .requests
            .measure(OWNERSHIP_PROBE.scope(
                (),
                scope(authority, self.fixture.transport.receiver_lease(&endpoint)),
            ))
            .await;
        let accepted_at = Instant::now();
        let accepted = matches!(lease, Ok(Some(_)));
        assert!(
            !matches!(lease, Ok(None)),
            "ownership probe requires a scoped Agent"
        );
        drop(lease);
        (accepted, now, accepted_at)
    }

    fn check_probe(&self, authority: &TestAuthority, start: Instant, end: Instant) {
        let wire = self.wire();
        let [(owner, _, challenge_at)] = wire.challenges.as_slice() else {
            panic!("expected one challenge: {wire:?}");
        };
        let [(confirmed, confirmation_at)] = wire.confirmations.as_slice() else {
            panic!("expected one confirmation: {wire:?}");
        };
        assert_eq!(owner, &authority.owner);
        assert_eq!(confirmed, owner);
        assert_eq!(wire.acknowledgements, 1);
        let renewals = authority.renewals.load(Ordering::SeqCst);
        assert_eq!(renewals, 1);
        assert_eq!(authority.confirmed_bindings.lock().unwrap().len(), 1);
        let [first, second] = self.requests.grants()[..] else {
            panic!("expected two ownership request grants");
        };
        let renewed = *authority.first_renewal.get().expect("fresh store renewal");
        assert!(start <= first && first <= *challenge_at && *challenge_at <= renewed);
        assert!(renewed <= second);
        assert!(second <= *confirmation_at && *confirmation_at <= end);
        assert!(end.duration_since(start) <= DEADLINE);
        eprintln!(
            "ownership challenge grant={:?} confirmation grant={:?} acknowledged={:?}",
            first - start,
            second - start,
            end - start
        );
    }

    async fn finish(&self) {
        self.fixture.transport.retire(&handle()).await.unwrap();
        self.fixture.drained().await;
        assert_eq!(*self.pool.waiting.lock().unwrap(), 0);
        let slots = *self.pool.slots.lock().unwrap();
        assert_eq!(slots.0, 0);
        assert_eq!(self.capacity().available_requests(), REQUEST_LIMIT);
        let peak = self.requests.peak();
        assert!((1..=REQUEST_LIMIT).contains(&peak));
        assert!(slots.1 <= SESSION_LIMIT as i64);
        eprintln!("peak request use={peak} peak session slots={}", slots.1);
    }
}

fn open_request(id: usize) -> OpenAgentCompleteRequest {
    let (mut request, _) = super::super::super::open::open_fixture();
    request.provenance.as_mut().unwrap().runtime.sandbox_id = "sandbox-one".into();
    request.request.rt_op_id = format!("{id:064x}");
    request.request.resources.agent_id = crate::AgentSlot::new(format!("startup-{id}"));
    request.request.resources.worktree.name = format!("worktree-{id}");
    request
}

fn start_open(harness: &Harness, id: usize) -> tokio::task::JoinHandle<Option<usize>> {
    let transport = harness.fixture.transport.clone();
    let requests = harness.requests.clone();
    let pool = harness.pool.clone();
    tokio::spawn(async move {
        let request = open_request(id);
        let mutation = HostedMutation::OpenComplete(request.clone());
        let result = requests
            .measure(STARTUP.scope(id, transport.exchange_mutation(&handle(), &mutation)))
            .await;
        match result {
            Ok(HostedMutationReceipt::OpenComplete(receipt)) => {
                assert_eq!(receipt.receipt.rt_op_id, request.request.rt_op_id);
                assert_eq!(
                    receipt.receipt.resources.agent_id,
                    request.request.resources.agent_id
                );
                Some(id)
            }
            Err(AdapterError::RuntimeCapacity(_)) => {
                pool.report(id, false);
                None
            }
            other => panic!("unexpected startup result: {other:?}"),
        }
    })
}

#[tokio::test]
async fn permit_starvation_forty_startups_leave_receiver_negotiation_responsive() {
    let h = Harness::start(false).await;
    h.fixture
        .state
        .hold_open_response
        .store(true, Ordering::SeqCst);
    let holder = start_open(&h, 0);
    timeout(Duration::from_secs(2), async {
        while h.fixture.state.requests.lock().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("holder reached the wire");
    h.pool.reached.lock().unwrap().remove(&0);
    assert_eq!(h.capacity().available_requests(), REQUEST_LIMIT - 1);
    let waiters: Vec<_> = (1..=WAITERS).map(|id| start_open(&h, id)).collect();
    let (waiting, refused) = h.pool.barrier().await;
    let available = h.capacity().available_requests();
    assert_eq!(*h.pool.waiting.lock().unwrap(), waiting as i64);
    assert_eq!(h.fixture.state.requests.lock().unwrap().len(), 1);
    let authority = TestAuthority::new(7);
    let (accepted, start, end) = h.probe(authority.clone()).await;
    if accepted {
        h.check_probe(&authority, start, end);
    } else {
        assert!(h.wire().challenges.is_empty());
        assert_eq!(
            authority.failure.get().unwrap().phase,
            OwnershipPhase::Challenge
        );
    }
    assert_eq!(*h.pool.waiting.lock().unwrap(), waiting as i64);
    eprintln!("queue waiting={waiting} refused={refused} available={available} probe={accepted} wire={:?}", &*h.wire());

    h.fixture
        .state
        .hold_open_response
        .store(false, Ordering::SeqCst);
    assert_eq!(
        timeout(Duration::from_secs(5), holder)
            .await
            .unwrap()
            .unwrap(),
        Some(0)
    );
    let mut finished = BTreeSet::from([0]);
    for waiter in waiters {
        if let Some(id) = timeout(Duration::from_secs(5), waiter)
            .await
            .unwrap()
            .unwrap()
        {
            assert!(finished.insert(id));
        }
    }
    let wire: Vec<_> = h
        .fixture
        .state
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter_map(|request| {
            let (headers, payload) = request.split_once("\r\n\r\n").unwrap();
            headers
                .starts_with(&format!("POST {OPEN_AGENT_COMPLETE_PATH} "))
                .then(|| {
                    let request: OpenAgentCompleteRequest = serde_json::from_str(payload).unwrap();
                    request.request.rt_op_id
                })
        })
        .collect();
    assert_eq!(wire.len(), finished.len());
    assert_eq!(
        wire.into_iter().collect::<BTreeSet<_>>(),
        finished.iter().map(|id| format!("{id:064x}")).collect()
    );
    h.finish().await;
    assert_eq!(
        (waiting, refused, available, accepted, finished.len()),
        (WAITERS, 0, REQUEST_LIMIT - 1, true, WAITERS + 1)
    );
}

fn fill(h: &Harness, class: RuntimeWorkloadClass) -> Vec<RuntimePermit> {
    h.requests.record(|| fill_capacity(h.capacity(), class))
}

fn fill_capacity(
    capacity: &Arc<RuntimeCapacityAuthority>,
    class: RuntimeWorkloadClass,
) -> Vec<RuntimePermit> {
    std::iter::from_fn(|| capacity.try_acquire(RuntimePermitKind::Request, class).ok()).collect()
}

#[tokio::test]
async fn permit_starvation_continuity_can_use_its_protected_request_slots() {
    let h = Harness::start(false).await;
    let held = fill(&h, RuntimeWorkloadClass::Ordinary);
    let available = h.capacity().available_requests();
    assert_eq!(held.len() + available, REQUEST_LIMIT);
    assert_eq!(available, h.capacity().config().request_reserve);
    let authority = TestAuthority::new(7);
    let (accepted, start, end) = h.probe(authority.clone()).await;
    if accepted {
        h.check_probe(&authority, start, end);
    } else {
        assert!(h.wire().challenges.is_empty());
    }
    eprintln!(
        "ordinary held={} continuity available={available} probe={accepted}",
        held.len()
    );
    h.requests.record(|| drop(held));
    h.finish().await;
    assert!(
        available > 0 && accepted,
        "ordinary admission must protect Continuity"
    );
}

async fn failed_confirmation(lose_reply: bool) -> OwnershipFailure {
    let h = Harness::start(lose_reply).await;
    let authority = TestAuthority::new(7);
    let held = Arc::new(StdMutex::new(Vec::new()));
    if !lose_reply {
        let retained = held.clone();
        let capacity = h.capacity().clone();
        *authority.before_confirmation.lock().unwrap() = Some(Box::new(move || {
            let permits = fill_capacity(&capacity, RuntimeWorkloadClass::Continuity);
            assert_eq!(permits.len(), REQUEST_LIMIT);
            *retained.lock().unwrap() = permits;
        }));
    }
    let (accepted, started, completed) = h.probe(authority.clone()).await;
    assert!(!accepted);
    assert!(completed - started <= DEADLINE + Duration::from_millis(100));
    assert_eq!(authority.renewals.load(Ordering::SeqCst), 1);
    assert!(authority.confirmed_bindings.lock().unwrap().is_empty());
    {
        let wire = h.wire();
        assert_eq!(wire.challenges.len(), 1);
        assert_eq!(wire.challenges[0].0, authority.owner);
        assert_eq!(wire.confirmations.len(), usize::from(lose_reply));
        assert_eq!(wire.acknowledgements, 0);
    }
    h.requests.record(|| held.lock().unwrap().clear());
    h.finish().await;
    let failure = *authority.failure.get().unwrap();
    assert_eq!(failure.phase, OwnershipPhase::Confirm);
    assert_eq!(failure.http_status, None);
    assert_eq!(failure.protocol, None);
    assert_eq!(failure.lease_ms, None);
    eprintln!("confirmation lost_reply={lose_reply} diagnostic={failure:?}");
    failure
}

#[tokio::test]
async fn permit_starvation_confirmation_preserves_pre_send_and_ambiguous_delivery() {
    let refused = failed_confirmation(false).await;
    let ambiguous = failed_confirmation(true).await;
    assert_ne!(refused, ambiguous, "ownership diagnostics must distinguish local refusal from applied confirmation with a lost reply");
}

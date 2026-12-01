use super::*;
use crate::{replicas::drain::Control, turns::TurnTracker};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, RwLock},
};

const ID: &str = "member-fixture";
const SERVER_START: i64 = 1_000_000;

enum WriteResult {
    UnknownBeforeApply,
    UnknownAfterApply,
    UnknownWithWrongVersion,
    UnknownWithWrongMember,
    Delayed(Duration),
}

#[derive(Clone)]
struct FixtureStore {
    started: Instant,
    state: Arc<Mutex<State>>,
}

struct State {
    clock_errors: VecDeque<Error>,
    writes: VecDeque<WriteResult>,
    observed_writes: Vec<(u64, Option<i64>, i64)>,
    reads: usize,
    member: Member,
    version: u64,
}

impl RenewalStore for FixtureStore {
    async fn clock(&self) -> Result<Clock, Error> {
        if let Some(error) = self.state.lock().unwrap().clock_errors.pop_front() {
            return Err(error);
        }
        Ok(Clock {
            millis: SERVER_START + self.started.elapsed().as_millis() as i64,
            started: Instant::now(),
        })
    }

    async fn members(&self, _: &str) -> Result<Members, Error> {
        let mut state = self.state.lock().unwrap();
        state.reads += 1;
        Ok(vec![(ID.into(), state.member.clone(), state.version)])
    }

    async fn write(
        &self,
        id: &str,
        member: &Member,
        version: u64,
        previous: Option<i64>,
    ) -> Result<u64, Error> {
        assert_eq!(id, ID);
        let scripted = {
            let mut state = self.state.lock().unwrap();
            state
                .observed_writes
                .push((version, previous, member.until_ms));
            if previous.is_some() {
                state.writes.pop_front()
            } else {
                assert!(member.draining);
                None
            }
        };
        if let Some(WriteResult::Delayed(delay)) = scripted {
            time::sleep(delay).await;
        }
        let mut state = self.state.lock().unwrap();
        if state.version != version {
            return Err(Error::Busy);
        }
        if matches!(scripted, Some(WriteResult::UnknownBeforeApply)) {
            return Err(Error::Unavailable);
        }
        state.member = member.clone();
        state.version += 1;
        match scripted {
            Some(WriteResult::UnknownWithWrongVersion) => {
                state.version += 1;
                Err(Error::Unavailable)
            }
            Some(WriteResult::UnknownWithWrongMember) => {
                state.member.instance = "d".repeat(64);
                Err(Error::Unavailable)
            }
            Some(WriteResult::UnknownAfterApply) => Err(Error::Unavailable),
            _ => Ok(state.version),
        }
    }
}

struct Fixture {
    membership: Membership,
    readiness: Readiness,
    store: FixtureStore,
    confirmed: Lease,
}

impl Fixture {
    fn new(writes: impl IntoIterator<Item = WriteResult>) -> Self {
        let started = Instant::now();
        let member = Member {
            kind: super::super::MEMBER_KIND.into(),
            deployment: "a".repeat(64),
            instance: "b".repeat(64),
            origin: "http://127.0.0.1:10000".into(),
            protocol: 1,
            until_ms: SERVER_START + LEASE.as_millis() as i64,
            draining: false,
        };
        let confirmed = Lease {
            member: member.clone(),
            version: 1,
            deadline: started + LEASE,
        };
        let view = Membership::view_for(
            vec![(ID.into(), member.clone(), 1)],
            ID,
            &confirmed,
            &Clock {
                millis: SERVER_START,
                started,
            },
        )
        .unwrap();
        let readiness = Readiness::initialized();
        readiness.require_replica_membership();
        readiness.replica_membership(true);
        let control = Control::new(
            Arc::new(crate::ingress::routing_plan::fixture::keys()),
            TurnTracker::new(readiness.clone()),
            10000,
            "https://fixture.invalid",
        );
        Self {
            membership: Membership {
                instance: member.instance.clone(),
                deployment: member.deployment.clone(),
                view: Arc::new(RwLock::new(view)),
                control,
            },
            readiness,
            store: FixtureStore {
                started,
                state: Arc::new(Mutex::new(State {
                    clock_errors: VecDeque::new(),
                    writes: writes.into_iter().collect(),
                    observed_writes: Vec::new(),
                    reads: 0,
                    member,
                    version: 1,
                })),
            },
            confirmed,
        }
    }

    async fn run(&self) -> tokio::task::JoinHandle<()> {
        let worker = tokio::spawn(run(
            self.membership.clone(),
            self.store.clone(),
            self.readiness.clone(),
            ID.into(),
            self.confirmed.clone(),
        ));
        tokio::task::yield_now().await;
        worker
    }

    fn assert_paused(&self) {
        assert!(!self.readiness.report().ready);
        assert!(!self.membership.control.is_draining());
        assert_eq!(self.membership.check_admission(), Err(Error::Unavailable));
        assert_eq!(
            self.membership.assignments(["work".to_owned()]),
            Err(Error::Unavailable)
        );
        assert!(self.membership.origin(&self.membership.instance).is_ok());
        assert_eq!(
            self.membership.view.read().unwrap().until,
            self.confirmed.deadline
        );
    }
}

async fn elapse(duration: Duration) {
    time::advance(duration).await;
    tokio::task::yield_now().await;
}

#[tokio::test(start_paused = true)]
async fn transient_clock_failure_pauses_admission_and_recovers_inside_the_old_deadline() {
    let fixture = Fixture::new([]);
    fixture
        .store
        .state
        .lock()
        .unwrap()
        .clock_errors
        .push_back(Error::Unavailable);
    let worker = fixture.run().await;
    elapse(RENEW).await;
    fixture.assert_paused();
    assert!(fixture
        .store
        .state
        .lock()
        .unwrap()
        .observed_writes
        .is_empty());
    elapse(FIRST_BACKOFF).await;
    assert!(fixture.readiness.report().ready);
    assert_eq!(fixture.membership.check_admission(), Ok(()));
    assert!(fixture.membership.view.read().unwrap().until > fixture.confirmed.deadline);
    fixture.membership.control.start();
    worker.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn ambiguous_renewal_accepts_only_the_exact_majority_readback() {
    for fault in [
        WriteResult::UnknownAfterApply,
        WriteResult::UnknownWithWrongVersion,
        WriteResult::UnknownWithWrongMember,
    ] {
        let should_recover = matches!(fault, WriteResult::UnknownAfterApply);
        let fixture = Fixture::new([fault]);
        let worker = fixture.run().await;
        elapse(RENEW).await;
        fixture.assert_paused();
        elapse(FIRST_BACKOFF).await;
        assert_eq!(fixture.readiness.report().ready, should_recover);
        assert_eq!(fixture.membership.control.is_draining(), !should_recover);
        {
            let state = fixture.store.state.lock().unwrap();
            assert_eq!(state.observed_writes.len(), 1);
            assert_eq!(state.reads, 1);
        }
        fixture.membership.control.start();
        worker.await.unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn previous_version_readback_retries_the_exact_proposal() {
    let fixture = Fixture::new([WriteResult::UnknownBeforeApply]);
    let worker = fixture.run().await;
    elapse(RENEW).await;
    fixture.assert_paused();
    elapse(FIRST_BACKOFF).await;
    assert!(fixture.readiness.report().ready);
    {
        let state = fixture.store.state.lock().unwrap();
        assert_eq!(state.version, 2);
        assert_eq!(state.reads, 2);
        let first = (
            1,
            Some(fixture.confirmed.member.until_ms),
            state.member.until_ms,
        );
        assert_eq!(state.observed_writes, [first, first]);
    }
    fixture.membership.control.start();
    worker.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn an_inflight_renewal_cannot_restore_authority_at_or_after_expiry() {
    for delay in [LEASE - RENEW, LEASE] {
        let fixture = Fixture::new([WriteResult::Delayed(delay)]);
        let worker = fixture.run().await;
        elapse(RENEW).await;
        assert_eq!(fixture.store.state.lock().unwrap().observed_writes.len(), 1);
        elapse(LEASE - RENEW).await;
        worker.await.unwrap();
        assert!(!fixture.readiness.report().ready);
        assert!(fixture.membership.control.is_draining());
        assert_eq!(fixture.membership.check_admission(), Err(Error::Lost));
        assert_eq!(
            fixture.membership.origin(&fixture.membership.instance),
            Err(Error::Lost)
        );
        let state = fixture.store.state.lock().unwrap();
        assert!(state.member.draining);
        assert_eq!(state.member.until_ms, fixture.confirmed.member.until_ms);
        assert_eq!(state.reads, 0);
    }
}

#[tokio::test(start_paused = true)]
async fn repeated_drain_during_ambiguity_cannot_reopen_admission_or_replace_the_successor() {
    let fixture = Fixture::new([WriteResult::UnknownAfterApply]);
    let worker = fixture.run().await;
    elapse(RENEW).await;
    fixture.assert_paused();
    for _ in 0..2 {
        fixture.membership.control.start();
    }
    elapse(FIRST_BACKOFF).await;
    worker.await.unwrap();
    assert!(!fixture.readiness.report().ready);
    assert_eq!(fixture.membership.check_admission(), Err(Error::Lost));
    let state = fixture.store.state.lock().unwrap();
    assert_eq!(
        state.version, 2,
        "the already committed successor must survive an older marker"
    );
    assert_eq!(state.reads, 0);
    assert_eq!(state.observed_writes.len(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_protocol_error_drains_without_retry_or_write() {
    let fixture = Fixture::new([]);
    fixture
        .store
        .state
        .lock()
        .unwrap()
        .clock_errors
        .push_back(Error::Corrupt);
    let worker = fixture.run().await;
    elapse(RENEW).await;
    worker.await.unwrap();
    assert!(fixture.membership.control.is_draining());
    assert!(!fixture.readiness.report().ready);
    assert!(fixture
        .store
        .state
        .lock()
        .unwrap()
        .observed_writes
        .is_empty());
}

#[tokio::test(start_paused = true)]
async fn insufficient_time_for_backoff_withdraws_the_old_authority() {
    let mut fixture = Fixture::new([]);
    let remaining = Duration::from_millis(50);
    fixture.confirmed.deadline = Instant::now() + RENEW + remaining;
    fixture.membership.view.write().unwrap().until = fixture.confirmed.deadline;
    fixture
        .store
        .state
        .lock()
        .unwrap()
        .clock_errors
        .push_back(Error::Unavailable);
    let worker = fixture.run().await;
    elapse(RENEW).await;
    fixture.assert_paused();
    elapse(remaining).await;
    worker.await.unwrap();
    let state = fixture.store.state.lock().unwrap();
    assert_eq!(
        state.observed_writes,
        [(1, None, fixture.confirmed.member.until_ms)]
    );
    assert!(state.member.draining);
    assert!(!fixture.readiness.report().ready);
    assert_eq!(fixture.membership.check_admission(), Err(Error::Lost));
}

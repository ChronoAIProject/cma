use std::{
    sync::{
        atomic::{AtomicI64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use cma_sandbox_ops::{
    outbox_attempt::{run_attempt, AttemptEffect, AttemptPort, EffectFailure, EffectOutcome},
    outbox_rules::*,
};

#[test]
fn outbox_deadline_rule() {
    assert_eq!(outbox_deadline(-10, u128::MAX), i64::MAX - 10);
    assert_eq!(outbox_deadline(i64::MAX - 1, 2), i64::MAX);
    assert_eq!(outbox_deadline(i64::MIN, 1), i64::MIN + 1);
}

#[test]
fn outbox_remaining_rule() {
    assert_eq!(outbox_remaining(4, 5), 0);
    assert_eq!(outbox_remaining(i64::MAX, i64::MIN), i64::MAX as u64);
    assert_eq!(outbox_remaining(5, 4), 1);
}

#[test]
fn outbox_effect_budget_rule() {
    assert_eq!(outbox_effect_budget(9, 10), 0);
    assert_eq!(outbox_effect_budget(11, 10), 1);
    assert_eq!(outbox_effect_budget(30_000, 0), 20_000);
}

#[test]
fn outbox_retry_delay_rule() {
    let delays = [0, 1, 2, 3, 4, 5, 6, u64::MAX].map(outbox_retry_delay);
    assert_eq!(delays, [1, 2, 5, 15, 30, 60, 60, 60]);
}

#[test]
fn outbox_claim_live_rule() {
    assert!(outbox_claim_live(9, 10));
    assert!(!outbox_claim_live(10, 10));
    assert!(!outbox_claim_live(11, 10));
}

#[test]
fn outbox_settlement_elapsed_rule() {
    assert_eq!(outbox_settlement_elapsed(false, 10, 20), None);
    assert_eq!(outbox_settlement_elapsed(true, 20, 10), Some(0));
    assert_eq!(outbox_settlement_elapsed(true, 10, 20), Some(10));
}

#[test]
fn outbox_poll_seconds_rule() {
    assert_eq!(outbox_poll_seconds(true), 10);
    assert_eq!(outbox_poll_seconds(false), 1);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResultWrite {
    Settle,
    Retry(i64),
    Reject,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Event {
    Claim { started: i64, expiry: i64 },
    Dispatch,
    RevisedClaim(i64),
    Finish { result: ResultWrite, at: i64 },
    Completed,
}

struct Claim {
    expires: i64,
    invalid: bool,
    events: Arc<Mutex<Vec<Event>>>,
}

struct Store {
    claim: Option<(i64, bool)>,
    events: Arc<Mutex<Vec<Event>>>,
}

impl Store {
    fn new(claim: Option<(i64, bool)>) -> Self {
        Self {
            claim,
            events: Arc::default(),
        }
    }
}

#[async_trait::async_trait]
impl AttemptPort for Store {
    type Candidate = u64;
    type Claim = Claim;
    type Result = ResultWrite;
    type Error = ();
    type Refusal = ();
    type Write = bool;

    async fn claim(
        &self,
        _: &u64,
        member: &str,
        started: i64,
        expiry: i64,
    ) -> Result<Option<Claim>, ()> {
        assert_eq!(member, "seat-incarnation");
        self.events
            .lock()
            .unwrap()
            .push(Event::Claim { started, expiry });
        Ok(self.claim.map(|(expires, invalid)| Claim {
            expires,
            invalid,
            events: Arc::clone(&self.events),
        }))
    }

    fn expires(claim: &Claim) -> i64 {
        claim.expires
    }

    fn invalid(claim: &Claim) -> Option<()> {
        claim.invalid.then_some(())
    }

    fn unavailable() {}

    fn attempts(row: &u64) -> u64 {
        *row
    }

    fn retry((): (), due: i64) -> ResultWrite {
        ResultWrite::Retry(due)
    }

    fn dead_letter((): ()) -> ResultWrite {
        ResultWrite::Reject
    }

    fn clamp(result: ResultWrite, min_due: i64) -> ResultWrite {
        match result {
            ResultWrite::Retry(due) => ResultWrite::Retry(due.max(min_due)),
            other => other,
        }
    }

    async fn finish(&self, claim: &Claim, result: ResultWrite, at: i64) -> Result<bool, ()> {
        assert!(Arc::ptr_eq(&self.events, &claim.events));
        let mut events = self.events.lock().unwrap();
        if self
            .claim
            .is_some_and(|(expires, _)| expires != claim.expires)
        {
            events.push(Event::RevisedClaim(claim.expires));
        }
        events.push(Event::Finish { result, at });
        Ok(result == ResultWrite::Settle)
    }

    fn completed(claim: &Claim, _: i64, _: i64, _: &bool) {
        claim.events.lock().unwrap().push(Event::Completed);
    }

    fn settled(disposition: bool) -> bool {
        disposition
    }
}

struct ReadyEffect<F>(F);

impl<F> AttemptEffect<Store> for ReadyEffect<F>
where
    F: FnOnce() -> Result<EffectOutcome<ResultWrite, bool>, EffectFailure<()>> + Send,
{
    async fn execute(
        self,
        _: &mut Claim,
    ) -> Result<EffectOutcome<ResultWrite, bool>, EffectFailure<()>> {
        (self.0)()
    }
}

#[tokio::test]
async fn settles_only_the_current_claim() {
    use Event::{Claim as Claimed, Completed, Dispatch, Finish};
    use ResultWrite::*;

    let claimed = Claimed {
        started: 100,
        expiry: 30_100,
    };
    let now = AtomicI64::new(100);
    let route = std::sync::atomic::AtomicBool::new(true);
    let current = || route.load(std::sync::atomic::Ordering::Relaxed);

    let store = Store::new(Some((101, false)));
    let result = run_attempt(
        &store,
        &2,
        "seat-incarnation",
        &current,
        ReadyEffect(|| {
            store.events.lock().unwrap().push(Dispatch);
            now.store(101, Ordering::Relaxed);
            Ok(EffectOutcome::Finish(Settle))
        }),
        || now.load(Ordering::Relaxed),
    )
    .await
    .unwrap();
    assert_eq!(result, Some(Duration::from_millis(1)));
    assert_eq!(
        *store.events.lock().unwrap(),
        [
            claimed,
            Dispatch,
            Finish {
                result: Settle,
                at: 101
            },
            Completed
        ]
    );

    now.store(100, Ordering::Relaxed);
    let store = Store::new(Some((100, false)));
    let result = run_attempt(
        &store,
        &2,
        "seat-incarnation",
        &current,
        ReadyEffect(|| panic!("expired claim dispatched")),
        || now.load(Ordering::Relaxed),
    )
    .await
    .unwrap();
    assert_eq!(result, None);
    assert_eq!(*store.events.lock().unwrap(), [claimed]);

    let store = Store::new(Some((200, true)));
    let result = run_attempt(
        &store,
        &2,
        "seat-incarnation",
        &current,
        ReadyEffect(|| panic!("invalid claim dispatched")),
        || now.load(Ordering::Relaxed),
    )
    .await
    .unwrap();
    assert_eq!(result, None);
    assert_eq!(
        *store.events.lock().unwrap(),
        [
            claimed,
            Finish {
                result: Reject,
                at: 100
            },
            Completed
        ]
    );

    let store = Store::new(Some((200, false)));
    let result = run_attempt(
        &store,
        &2,
        "seat-incarnation",
        &current,
        ReadyEffect(|| {
            store.events.lock().unwrap().push(Dispatch);
            Ok(EffectOutcome::AlreadySettledInTx(true))
        }),
        || now.load(Ordering::Relaxed),
    )
    .await
    .unwrap();
    assert_eq!(result, Some(Duration::ZERO));
    assert_eq!(
        *store.events.lock().unwrap(),
        [claimed, Dispatch, Completed]
    );

    let store = Store::new(Some((200, false)));
    let result = run_attempt(
        &store,
        &2,
        "seat-incarnation",
        &current,
        ReadyEffect(|| {
            store.events.lock().unwrap().push(Dispatch);
            Err(EffectFailure::Retry(()))
        }),
        || now.load(Ordering::Relaxed),
    )
    .await
    .unwrap();
    assert_eq!(result, None);
    assert_eq!(
        *store.events.lock().unwrap(),
        [
            claimed,
            Dispatch,
            Finish {
                result: Retry(5_100),
                at: 100
            },
            Completed
        ]
    );

    let store = Store::new(Some((200, false)));
    let result = run_attempt(
        &store,
        &2,
        "seat-incarnation",
        &current,
        ReadyEffect(|| {
            store.events.lock().unwrap().push(Dispatch);
            route.store(false, std::sync::atomic::Ordering::Relaxed);
            Ok(EffectOutcome::Finish(Settle))
        }),
        || now.load(Ordering::Relaxed),
    )
    .await
    .unwrap();
    assert_eq!(result, None);
    assert_eq!(*store.events.lock().unwrap(), [claimed, Dispatch]);
}

struct PendingEffect;

impl AttemptEffect<Store> for PendingEffect {
    async fn execute(
        self,
        claim: &mut Claim,
    ) -> Result<EffectOutcome<ResultWrite, bool>, EffectFailure<()>> {
        claim.events.lock().unwrap().push(Event::Dispatch);
        claim.expires = 300;
        std::future::pending().await
    }
}

#[tokio::test(start_paused = true)]
async fn timed_out_send_effect_keeps_the_mutated_claim_for_retry() {
    fn send_future<F: std::future::Future + Send>(future: F) -> F {
        future
    }

    let store = Store::new(Some((200, false)));
    let result = send_future(run_attempt(
        &store,
        &2,
        "seat-incarnation",
        &|| true,
        PendingEffect,
        || 100,
    ))
    .await
    .unwrap();

    assert_eq!(result, None);
    assert_eq!(
        *store.events.lock().unwrap(),
        [
            Event::Claim {
                started: 100,
                expiry: 30_100
            },
            Event::Dispatch,
            Event::RevisedClaim(300),
            Event::Finish {
                result: ResultWrite::Retry(5_100),
                at: 100
            },
            Event::Completed,
        ]
    );
}

#[derive(Debug, PartialEq, Eq)]
enum PassCall {
    Refill(Vec<u16>, String, u16, i64),
    RefillDeferred,
    Due(Vec<u16>, u16, i64),
    Attempt(u16, String, bool),
    Settled(u16, std::time::Duration),
    ClaimWriteFailed(u16),
    Patrol(Vec<u16>, String),
}

struct PassRecorder {
    calls: std::sync::Mutex<Vec<PassCall>>,
    attempt_result: Result<Option<std::time::Duration>, &'static str>,
    due_error: bool,
    patrol_error: bool,
}

#[async_trait::async_trait]
impl cma_sandbox_ops::outbox_pass::OutboxPassPort for PassRecorder {
    type Candidate = u16;
    type Error = &'static str;

    fn now_ms(&self) -> i64 {
        31
    }

    fn current_bucket(&self, placement_revision: u64, bucket: u16) -> bool {
        let current = layer2_core::agent_ownership::WorkScope {
            member_instance_id: "member",
            protocol: 1,
            buckets: &[2, 7],
            placement_revision: 17,
        };
        current.accepts_placement(placement_revision, bucket, bucket)
    }

    fn shard(candidate: &u16) -> u16 {
        *candidate
    }

    async fn activate_refills(
        &self,
        scope: &layer2_core::agent_ownership::WorkScope<'_>,
        current: &cma_sandbox_ops::outbox_pass::CurrentBucket<'_>,
        limit: u16,
        at: i64,
    ) -> Result<(), Self::Error> {
        assert!(current(2));
        assert!(!current(3));
        self.calls.lock().unwrap().push(PassCall::Refill(
            scope.buckets.to_vec(),
            scope.member_instance_id.into(),
            limit,
            at,
        ));
        Err("deferred refill")
    }

    fn refill_deferred(&self, error: &&'static str) {
        assert_eq!(*error, "deferred refill");
        self.calls.lock().unwrap().push(PassCall::RefillDeferred);
    }

    async fn settle_expired_credentials(
        &self,
        scope: &layer2_core::agent_ownership::WorkScope<'_>,
        current: &cma_sandbox_ops::outbox_pass::CurrentBucket<'_>,
        limit: u16,
    ) {
        assert_eq!(scope.buckets, &[2, 7]);
        assert!(current(2));
        assert!(!current(3));
        assert_eq!(limit, 32);
        assert!(!self
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|call| matches!(call, PassCall::Due(..))));
    }

    async fn due_candidates(
        &self,
        buckets: &[u16],
        at: i64,
        limit: u16,
    ) -> Result<Vec<u16>, Self::Error> {
        self.calls
            .lock()
            .unwrap()
            .push(PassCall::Due(buckets.to_vec(), limit, at));
        if self.due_error {
            return Err("due read");
        }
        Ok(vec![2])
    }

    async fn attempt(
        &self,
        candidate: &u16,
        member: &str,
        current: &cma_sandbox_ops::outbox_pass::Current<'_>,
    ) -> Result<Option<std::time::Duration>, Self::Error> {
        self.calls
            .lock()
            .unwrap()
            .push(PassCall::Attempt(*candidate, member.into(), current()));
        self.attempt_result
    }

    fn settled(&self, candidate: &u16, elapsed: std::time::Duration) {
        self.calls
            .lock()
            .unwrap()
            .push(PassCall::Settled(*candidate, elapsed));
    }

    fn claim_write_failed(&self, candidate: &u16) {
        self.calls
            .lock()
            .unwrap()
            .push(PassCall::ClaimWriteFailed(*candidate));
    }

    async fn patrol(
        &self,
        scope: &layer2_core::agent_ownership::WorkScope<'_>,
        current: &cma_sandbox_ops::outbox_pass::CurrentBucket<'_>,
    ) -> Result<(), Self::Error> {
        assert!(current(7));
        self.calls.lock().unwrap().push(PassCall::Patrol(
            scope.buckets.to_vec(),
            scope.member_instance_id.into(),
        ));
        if self.patrol_error {
            return Err("late mint patrol");
        }
        Ok(())
    }
}

#[tokio::test]
async fn outbox_pass_preserves_scope_order_and_settlement_wake() {
    use cma_sandbox_ops::outbox_pass::run_pass;
    use layer2_core::agent_ownership::WorkScope;
    use std::{sync::Mutex, time::Duration};

    let buckets = [2, 7];
    let scope = |revision| WorkScope {
        member_instance_id: "member",
        protocol: 1,
        buckets: &buckets,
        placement_revision: revision,
    };
    let elapsed = Duration::from_micros(8_001);
    for (attempt_result, report) in [
        (Ok(Some(elapsed)), Some(PassCall::Settled(2, elapsed))),
        (Ok(None), None),
        (Err("write"), Some(PassCall::ClaimWriteFailed(2))),
    ] {
        let port = PassRecorder {
            calls: Mutex::new(Vec::new()),
            attempt_result,
            due_error: false,
            patrol_error: false,
        };
        assert!(!run_pass(&port, None, true, true).await.unwrap());
        assert!(port.calls.lock().unwrap().is_empty());
        assert!(run_pass(&port, Some(scope(17)), true, true).await.unwrap());
        let mut expected = vec![
            PassCall::Refill(buckets.to_vec(), "member".into(), 32, 31),
            PassCall::RefillDeferred,
            PassCall::Due(buckets.to_vec(), 32, 31),
            PassCall::Attempt(2, "member".into(), true),
        ];
        expected.extend(report);
        expected.push(PassCall::Patrol(buckets.to_vec(), "member".into()));
        assert_eq!(*port.calls.lock().unwrap(), expected);
    }

    let read_failure = PassRecorder {
        calls: Mutex::new(Vec::new()),
        attempt_result: Ok(None),
        due_error: true,
        patrol_error: false,
    };
    assert_eq!(
        run_pass(&read_failure, Some(scope(17)), true, false).await,
        Err("due read")
    );
    assert_eq!(
        *read_failure.calls.lock().unwrap(),
        [PassCall::Due(buckets.to_vec(), 32, 31)]
    );

    let stale = PassRecorder {
        calls: Mutex::new(Vec::new()),
        attempt_result: Ok(None),
        due_error: false,
        patrol_error: false,
    };
    assert!(run_pass(&stale, Some(scope(16)), false, false)
        .await
        .unwrap());
    assert_eq!(
        *stale.calls.lock().unwrap(),
        [
            PassCall::Due(buckets.to_vec(), 32, 31),
            PassCall::Attempt(2, "member".into(), false),
        ]
    );

    let late_failure = PassRecorder {
        calls: Mutex::new(Vec::new()),
        patrol_error: true,
        ..stale
    };
    assert_eq!(
        run_pass(&late_failure, Some(scope(17)), true, false).await,
        Err("late mint patrol")
    );
    assert_eq!(
        *late_failure.calls.lock().unwrap(),
        [
            PassCall::Due(buckets.to_vec(), 32, 31),
            PassCall::Attempt(2, "member".into(), true),
            PassCall::Patrol(buckets.to_vec(), "member".into()),
        ]
    );
}

use std::{
    cell::Cell,
    sync::{Arc, Mutex},
    time::Duration,
};

use cma_sandbox_ops::{
    outbox_attempt::{run_attempt, AttemptPort, EffectFailure, EffectOutcome},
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
        self.events
            .lock()
            .unwrap()
            .push(Event::Finish { result, at });
        Ok(result == ResultWrite::Settle)
    }

    fn completed(claim: &Claim, _: i64, _: i64, _: &bool) {
        claim.events.lock().unwrap().push(Event::Completed);
    }

    fn settled(disposition: bool) -> bool {
        disposition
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
    let now = Cell::new(100);
    let route = std::sync::atomic::AtomicBool::new(true);
    let current = || route.load(std::sync::atomic::Ordering::Relaxed);

    let store = Store::new(Some((101, false)));
    let result = run_attempt(
        &store,
        &2,
        "seat-incarnation",
        &current,
        async |_| {
            store.events.lock().unwrap().push(Dispatch);
            now.set(101);
            Ok(EffectOutcome::Finish(Settle))
        },
        || now.get(),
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

    now.set(100);
    let store = Store::new(Some((100, false)));
    let result = run_attempt(
        &store,
        &2,
        "seat-incarnation",
        &current,
        async |_| panic!("expired claim dispatched"),
        || now.get(),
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
        async |_| panic!("invalid claim dispatched"),
        || now.get(),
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
        async |_| {
            store.events.lock().unwrap().push(Dispatch);
            Ok(EffectOutcome::AlreadySettledInTx(true))
        },
        || now.get(),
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
        async |_| {
            store.events.lock().unwrap().push(Dispatch);
            Err(EffectFailure::Retry(()))
        },
        || now.get(),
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
        async |_| {
            store.events.lock().unwrap().push(Dispatch);
            route.store(false, std::sync::atomic::Ordering::Relaxed);
            Ok(EffectOutcome::Finish(Settle))
        },
        || now.get(),
    )
    .await
    .unwrap();
    assert_eq!(result, None);
    assert_eq!(*store.events.lock().unwrap(), [claimed, Dispatch]);
}

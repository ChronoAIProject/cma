use super::Outcome;

use std::future::{poll_fn, Future};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};

use cma_operation_runner::fenced_timeout::stop_agent::{
    execute_agent_stop, StopAgentPort,
};
use cma_operation_runner::fenced_timeout::stop_agent_rules::{StopDispatch, StopReply};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Effect {
    Dispatch,
    ConfirmLease,
    Validate(u64),
    Settle { lease: u64, receipt: u64 },
    Retry { lease: u64, error: u64 },
}

struct Recorder {
    dispatch: Mutex<Option<StopDispatch<u64, u64>>>,
    ready: AtomicBool,
    custody: Result<u64, Effect>,
    settlement: Outcome,
    fail: Option<Effect>,
    effects: Mutex<Vec<Effect>>,
}

impl Recorder {
    fn new(
        dispatch: StopDispatch<u64, u64>,
        custody: Result<u64, Effect>,
        fail: Option<Effect>,
        settlement: Outcome,
    ) -> Self {
        Self {
            dispatch: Mutex::new(Some(dispatch)),
            ready: AtomicBool::new(true),
            custody,
            settlement,
            fail,
            effects: Mutex::default(),
        }
    }

    fn record(&self, effect: Effect) -> Result<(), Effect> {
        self.effects.lock().unwrap().push(effect);
        if self.fail == Some(effect) {
            Err(effect)
        } else {
            Ok(())
        }
    }

    fn assert_finished(&self, expected: Result<Outcome, Effect>, effects: &[Effect]) {
        let mut future = std::pin::pin!(execute_agent_stop(self));
        let mut context = Context::from_waker(Waker::noop());
        assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(expected));
        assert_eq!(*self.effects.lock().unwrap(), effects);
    }
}

impl StopAgentPort for Recorder {
    type Lease = u64;
    type Reply = u64;
    type Retry = u64;
    type Receipt = u64;
    type Error = Effect;

    async fn dispatch(&self) -> StopDispatch<u64, u64> {
        self.record(Effect::Dispatch).unwrap();
        poll_fn(|_| {
            if self.ready.load(Ordering::Acquire) {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await;
        self.dispatch.lock().unwrap().take().unwrap()
    }

    fn confirm_lease(&self) -> Result<u64, Effect> {
        self.record(Effect::ConfirmLease)?;
        self.custody
    }

    fn validate_receipt(&self, reply: u64) -> Result<u64, Effect> {
        self.record(Effect::Validate(reply))?;
        Ok(reply + 1)
    }

    async fn settle(&self, lease: u64, receipt: u64) -> Result<Outcome, Effect> {
        self.record(Effect::Settle { lease, receipt })?;
        Ok(self.settlement)
    }

    async fn retry(&self, lease: u64, error: u64) -> Result<Outcome, Effect> {
        self.record(Effect::Retry { lease, error })?;
        Ok(Outcome::RetryScheduled)
    }
}

#[test]
fn stop_receipt_requires_fresh_custody_and_validation() {
    use Effect::*;
    use StopDispatch::Reply;

    let provider_reply = || Reply(StopReply::Accepted(17));
    let settled = Settle {
        lease: 10,
        receipt: 18,
    };
    for outcome in [Outcome::Published, Outcome::StaleFence, Outcome::Superseded] {
        Recorder::new(provider_reply(), Ok(10), None, outcome).assert_finished(
            Ok(outcome),
            &[Dispatch, ConfirmLease, Validate(17), settled],
        );
    }
    Recorder::new(
        provider_reply(),
        Ok(10),
        Some(Validate(17)),
        Outcome::Published,
    )
    .assert_finished(Err(Validate(17)), &[Dispatch, ConfirmLease, Validate(17)]);
    Recorder::new(provider_reply(), Ok(10), Some(settled), Outcome::Published).assert_finished(
        Err(settled),
        &[Dispatch, ConfirmLease, Validate(17), settled],
    );

    for reply in [
        StopReply::Accepted(17),
        StopReply::Failed(29),
        StopReply::StaleFence,
        StopReply::AccessRevoked,
        StopReply::TimedOut,
    ] {
        Recorder::new(Reply(reply), Err(ConfirmLease), None, Outcome::Published)
            .assert_finished(Err(ConfirmLease), &[Dispatch, ConfirmLease]);
    }
}

#[test]
fn stop_provider_refusals_keep_their_exact_routes() {
    use Effect::*;
    use StopDispatch::Reply;

    for (reply, outcome) in [
        (StopReply::TimedOut, Outcome::AwaitingQuiescence),
        (StopReply::StaleFence, Outcome::StaleFence),
        (StopReply::AccessRevoked, Outcome::Superseded),
    ] {
        Recorder::new(Reply(reply), Ok(10), None, Outcome::Published)
            .assert_finished(Ok(outcome), &[Dispatch, ConfirmLease]);
    }
    let retry = Retry {
        lease: 10,
        error: 29,
    };
    Recorder::new(
        Reply(StopReply::Failed(29)),
        Ok(10),
        None,
        Outcome::Published,
    )
    .assert_finished(
        Ok(Outcome::RetryScheduled),
        &[Dispatch, ConfirmLease, retry],
    );
    Recorder::new(
        Reply(StopReply::Failed(29)),
        Ok(10),
        Some(retry),
        Outcome::Published,
    )
    .assert_finished(Err(retry), &[Dispatch, ConfirmLease, retry]);
}

#[test]
fn pending_stop_and_a_lost_watch_precede_all_post_effect_calls() {
    use Effect::*;

    let port = Recorder::new(StopDispatch::CustodyLost, Ok(10), None, Outcome::Published);
    port.ready.store(false, Ordering::Release);
    let mut future = std::pin::pin!(execute_agent_stop(&port));
    let mut context = Context::from_waker(Waker::noop());

    assert!(future.as_mut().poll(&mut context).is_pending());
    assert_eq!(*port.effects.lock().unwrap(), [Dispatch]);
    port.ready.store(true, Ordering::Release);
    assert_eq!(
        future.as_mut().poll(&mut context),
        Poll::Ready(Ok(Outcome::AwaitingQuiescence)),
    );
    assert_eq!(*port.effects.lock().unwrap(), [Dispatch]);
}

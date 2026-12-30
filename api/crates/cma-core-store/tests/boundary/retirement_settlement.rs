use std::future::{poll_fn, Future};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};

use cma_core_store::sandbox_transactions::retirement_settlement::{
    retirement_can_publish, RetirementFinalityPort,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Effect {
    ReadSeal,
    ReadPoolClaim,
    ReadArchive,
    Publish,
}

struct Recorder<'a> {
    results: [Result<bool, Effect>; 3],
    calls: &'a Mutex<Vec<Effect>>,
    seal_ready: &'a AtomicBool,
    pool_ready: &'a AtomicBool,
}

async fn wait_for_observation(ready: &AtomicBool) {
    poll_fn(|_| {
        if ready.load(Ordering::Acquire) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await;
}

impl RetirementFinalityPort for Recorder<'_> {
    type Error = Effect;

    async fn seal_is_settled(&mut self) -> Result<bool, Effect> {
        self.calls.lock().unwrap().push(Effect::ReadSeal);
        wait_for_observation(self.seal_ready).await;
        self.results[0]
    }

    async fn pool_claim_is_outstanding(&mut self) -> Result<bool, Effect> {
        self.calls.lock().unwrap().push(Effect::ReadPoolClaim);
        wait_for_observation(self.pool_ready).await;
        self.results[1]
    }

    fn archive_is_pending(&self) -> Result<bool, Effect> {
        self.calls.lock().unwrap().push(Effect::ReadArchive);
        self.results[2]
    }
}

fn run(results: [Result<bool, Effect>; 3], order: &[Effect], expected: Result<bool, Effect>) {
    let calls = Mutex::default();
    let ready = AtomicBool::new(true);
    let mut port = Recorder {
        results,
        calls: &calls,
        seal_ready: &ready,
        pool_ready: &ready,
    };
    let flush = async {
        let allowed = retirement_can_publish(&mut port).await?;
        if allowed {
            port.calls.lock().unwrap().push(Effect::Publish);
        }
        Ok(allowed)
    };
    {
        let mut future = std::pin::pin!(flush);
        let mut context = Context::from_waker(Waker::noop());
        assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(expected));
    }
    assert_eq!(calls.into_inner().unwrap(), order);
}

#[test]
fn settlement_checks_follow_the_original_transaction_order() {
    use Effect::*;

    let order = [ReadSeal, ReadPoolClaim, ReadArchive, Publish];
    let settled = [Ok(true), Ok(false), Ok(false)];
    run(settled, &order, Ok(true));

    for (index, &effect) in order[..3].iter().enumerate() {
        let mut pending = settled;
        pending[index] = settled[index].map(|result| !result);
        run(pending, &order[..=index], Ok(false));

        let mut failed = settled;
        failed[index] = Err(effect);
        run(failed, &order[..=index], Err(effect));
    }
}

#[test]
fn settlement_does_not_skip_either_pending_await() {
    use Effect::*;

    let calls = Mutex::default();
    let seal = AtomicBool::new(false);
    let pool = AtomicBool::new(false);
    let mut port = Recorder {
        results: [Ok(true), Ok(false), Ok(false)],
        calls: &calls,
        seal_ready: &seal,
        pool_ready: &pool,
    };
    let mut future = std::pin::pin!(retirement_can_publish(&mut port));
    let mut context = Context::from_waker(Waker::noop());

    assert!(future.as_mut().poll(&mut context).is_pending());
    assert_eq!(*calls.lock().unwrap(), [ReadSeal]);
    seal.store(true, Ordering::Release);

    assert!(future.as_mut().poll(&mut context).is_pending());
    assert_eq!(*calls.lock().unwrap(), [ReadSeal, ReadPoolClaim]);
    pool.store(true, Ordering::Release);

    assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(Ok(true)));
    assert_eq!(
        *calls.lock().unwrap(),
        [ReadSeal, ReadPoolClaim, ReadArchive]
    );
}

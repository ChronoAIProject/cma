use super::Outcome;
use cma_operation_runner::fenced_timeout::control_retry_custody::{
    control_retry_custody, ControlRetryCustody,
};
use cma_operation_runner::fenced_timeout::delete_agent::{execute_agent_delete, DeleteAgentPort};
use cma_operation_runner::fenced_timeout::delete_agent_rules::{
    control_retry_delay, control_retry_write_delay, DeletePurgeFailure,
};

use std::future::{poll_fn, Future};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Effect {
    Purge,
    Settle(u64),
    Retry(u64),
}

type PurgeResult = Result<Option<u64>, DeletePurgeFailure<u64>>;
type EffectResult = Result<Outcome, &'static str>;

struct Recorder {
    reply: Mutex<Option<PurgeResult>>,
    ready: AtomicBool,
    effects: Mutex<Vec<Effect>>,
    settle_result: EffectResult,
    retry_result: EffectResult,
}

impl Recorder {
    fn new(reply: PurgeResult) -> Self {
        Self {
            reply: Mutex::new(Some(reply)),
            ready: AtomicBool::new(true),
            effects: Mutex::new(Vec::new()),
            settle_result: Ok(Outcome::Published),
            retry_result: Ok(Outcome::RetryScheduled),
        }
    }

    fn assert_finished(&self, result: EffectResult, effects: &[Effect]) {
        let mut future = std::pin::pin!(execute_agent_delete(self));
        let mut context = Context::from_waker(Waker::noop());
        assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(result));
        assert_eq!(*self.effects.lock().unwrap(), effects);
    }
}

impl DeleteAgentPort for Recorder {
    type Receipt = u64;
    type Retry = u64;
    type Error = &'static str;

    async fn purge(&self) -> PurgeResult {
        self.effects.lock().unwrap().push(Effect::Purge);
        poll_fn(|_| {
            if self.ready.load(Ordering::Acquire) {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await;
        self.reply
            .lock()
            .unwrap()
            .take()
            .expect("one provider purge")
    }

    async fn settle(&self, receipt: u64) -> EffectResult {
        self.effects.lock().unwrap().push(Effect::Settle(receipt));
        self.settle_result
    }

    async fn retry(&self, error: u64) -> EffectResult {
        self.effects.lock().unwrap().push(Effect::Retry(error));
        self.retry_result
    }
}

#[test]
fn delete_settlement_waits_for_the_exact_purge_reply() {
    let recorder = Recorder::new(Ok(Some(17)));
    recorder.ready.store(false, Ordering::Release);
    let mut future = std::pin::pin!(execute_agent_delete(&recorder));
    let mut context = Context::from_waker(Waker::noop());
    assert!(future.as_mut().poll(&mut context).is_pending());
    assert_eq!(*recorder.effects.lock().unwrap(), [Effect::Purge]);

    recorder.ready.store(true, Ordering::Release);
    assert_eq!(
        future.as_mut().poll(&mut context),
        Poll::Ready(Ok(Outcome::Published))
    );
    assert_eq!(
        *recorder.effects.lock().unwrap(),
        [Effect::Purge, Effect::Settle(17)]
    );
}

#[test]
fn delete_refusals_and_guarded_store_results_keep_their_routes() {
    use DeletePurgeFailure::*;
    for (reply, result) in [
        (Ok(None), Outcome::AwaitingQuiescence),
        (Err(StaleFence), Outcome::StaleFence),
        (Err(AccessRevoked), Outcome::Superseded),
    ] {
        Recorder::new(reply).assert_finished(Ok(result), &[Effect::Purge]);
    }

    let failure = Recorder::new(Err(Retryable(29)));
    failure.assert_finished(
        Ok(Outcome::RetryScheduled),
        &[Effect::Purge, Effect::Retry(29)],
    );
    let mut failure = Recorder::new(Err(Retryable(29)));
    failure.retry_result = Err("retry store refused");
    failure.assert_finished(
        Err("retry store refused"),
        &[Effect::Purge, Effect::Retry(29)],
    );

    for outcome in [
        Ok(Outcome::StaleFence),
        Ok(Outcome::Superseded),
        Err("guarded write refused"),
    ] {
        let mut evidence = Recorder::new(Ok(Some(19)));
        evidence.settle_result = outcome;
        evidence.assert_finished(outcome, &[Effect::Purge, Effect::Settle(19)]);
    }
}

#[test]
fn receiver_retry_preserves_the_floor_cap_and_exact_duration() {
    use std::time::Duration;

    for (hold, stop, configured, expected) in [
        (true, true, 1_000_000_001, 30_000_000_000),
        (true, false, 29_999_999_999, 30_000_000_000),
        (true, true, 30_000_000_000, 30_000_000_000),
        (true, false, 30_000_000_001, 30_000_000_001),
        (false, true, 1_000_000_001, 1_000_000_000),
        (false, true, 1_000_000_000, 1_000_000_000),
        (false, true, 999_999_999, 999_999_999),
        (false, false, 1_000_000_001, 1_000_000_001),
    ] {
        let configured = Duration::from_nanos(configured);
        let chosen = control_retry_delay(hold, stop, configured.as_nanos())
            .map_or(configured, Duration::from_secs);
        assert_eq!(chosen, Duration::from_nanos(expected));
    }
}

#[test]
fn receiver_retry_passes_the_base_until_the_policy_parks() {
    use std::time::Duration;

    let base = Duration::new(1, 1);
    let backoff = base * 16;
    let parked = Duration::new(1_800, 1);
    assert_eq!(control_retry_write_delay(base, backoff, false), base);
    assert_eq!(control_retry_write_delay(base, parked, true), parked);
    assert_eq!(control_retry_write_delay(base, base, true), base);
}

#[test]
fn receiver_retry_uses_the_exact_renewal_and_orders_the_fence_refusal_first() {
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};

    for kind in [MajorOpKind::StopAgent, MajorOpKind::DeleteAgent] {
        let admitted =
            ActiveOpLease::successor(None, "control".into(), kind, "holder".into(), 1_000).unwrap();
        let fence = admitted.op_fence;
        let live = admitted.renew(2_000).unwrap();
        assert!(matches!(
            control_retry_custody(fence + 1, None, &admitted),
            ControlRetryCustody::StaleFence
        ));
        assert!(matches!(
            control_retry_custody(fence, None, &admitted),
            ControlRetryCustody::Superseded
        ));
        assert!(matches!(
            control_retry_custody(fence, Some(&admitted), &admitted),
            ControlRetryCustody::CheckClaim(lease) if std::ptr::eq(lease, &admitted)
        ));
        assert!(matches!(
            control_retry_custody(fence, Some(&live), &admitted),
            ControlRetryCustody::CheckClaim(lease) if std::ptr::eq(lease, &live)
        ));
        let mut wrong_operation = live.clone();
        wrong_operation.op_id.push_str("-other");
        let mut wrong_owner = live.clone();
        wrong_owner.owner_member.push_str("-other");
        let mut shortened = live.clone();
        shortened.lease_until_ms = admitted.lease_until_ms - 1;
        for changed in [&wrong_operation, &wrong_owner, &shortened] {
            assert!(matches!(
                control_retry_custody(fence, Some(changed), &admitted),
                ControlRetryCustody::Superseded
            ));
        }
    }
}

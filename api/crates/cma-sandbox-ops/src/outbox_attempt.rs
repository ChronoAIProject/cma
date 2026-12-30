//! Run one compensation attempt using the store's existing claim and writes.

use crate::outbox_rules::{
    outbox_claim_live, outbox_deadline, outbox_effect_budget, outbox_retry_delay,
    outbox_settlement_elapsed,
};
use std::{future::Future, time::Duration};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectFailure<E> {
    Retry(E),
    Permanent(E),
    CustodyLost,
}

pub enum EffectOutcome<R, W> {
    Finish(R),
    AlreadySettledInTx(W),
}

#[async_trait::async_trait]
pub trait AttemptPort: Sync {
    type Candidate: Sync;
    type Claim: Send + Sync;
    type Result: Send;
    type Error;
    type Refusal: Send;
    type Write: Send;

    async fn claim(
        &self,
        candidate: &Self::Candidate,
        member: &str,
        started: i64,
        expiry: i64,
    ) -> Result<Option<Self::Claim>, Self::Error>;
    fn expires(claim: &Self::Claim) -> i64;
    fn invalid(claim: &Self::Claim) -> Option<Self::Refusal>;
    fn unavailable() -> Self::Refusal;
    fn attempts(candidate: &Self::Candidate) -> u64;
    fn retry(result: Self::Refusal, due: i64) -> Self::Result;
    fn dead_letter(result: Self::Refusal) -> Self::Result;
    fn clamp(result: Self::Result, min_due: i64) -> Self::Result;
    async fn finish(
        &self,
        claim: &Self::Claim,
        result: Self::Result,
        at: i64,
    ) -> Result<Self::Write, Self::Error>;
    fn completed(claim: &Self::Claim, started: i64, finished: i64, disposition: &Self::Write);
    fn settled(disposition: Self::Write) -> bool;
}

/// Dispatches the provider effect while the worker retains the same claim for settlement.
pub trait AttemptEffect<P: AttemptPort> {
    fn execute(
        self,
        claim: &mut P::Claim,
    ) -> impl Future<Output = Result<EffectOutcome<P::Result, P::Write>, EffectFailure<P::Refusal>>> + Send;
}

impl<P, F, R> AttemptEffect<P> for F
where
    P: AttemptPort,
    F: FnOnce(&mut P::Claim) -> R,
    R: Future<Output = Result<EffectOutcome<P::Result, P::Write>, EffectFailure<P::Refusal>>>
        + Send,
{
    // formal: blocked — invoke the supplied effect with the existing claim | outbox_worker::settles_only_the_current_claim
    fn execute(
        self,
        claim: &mut P::Claim,
    ) -> impl Future<Output = Result<EffectOutcome<P::Result, P::Write>, EffectFailure<P::Refusal>>> + Send
    {
        self(claim)
    }
}

// formal: blocked — Store and Tokio effects between routing/custody observations and proved millisecond policy | outbox_worker::settles_only_the_current_claim
pub async fn run_attempt<P: AttemptPort>(
    port: &P,
    row: &P::Candidate,
    member: &str,
    is_current: &(dyn Fn() -> bool + Send + Sync),
    effect: impl AttemptEffect<P>,
    clock: impl Fn() -> i64,
) -> Result<Option<Duration>, P::Error> {
    if !is_current() {
        return Ok(None);
    }
    let started = clock();
    let expiry = outbox_deadline(started, 30_000);
    let Some(mut claim) = port.claim(row, member, started, expiry).await? else {
        return Ok(None);
    };
    if !is_current() || !outbox_claim_live(clock(), P::expires(&claim)) {
        return Ok(None);
    }
    let result = match P::invalid(&claim) {
        Some(error) => Err(EffectFailure::Permanent(error)),
        None => {
            let budget = Duration::from_millis(outbox_effect_budget(P::expires(&claim), clock()));
            tokio::time::timeout(budget, effect.execute(&mut claim))
                .await
                .unwrap_or_else(|_| Err(EffectFailure::Retry(P::unavailable())))
        }
    };
    if !is_current() {
        return Ok(None);
    }
    let finished = clock();
    let outcome = match result {
        Ok(EffectOutcome::AlreadySettledInTx(committed)) => committed,
        Ok(EffectOutcome::Finish(result)) => {
            let result = P::clamp(result, outbox_deadline(finished, 1));
            port.finish(&claim, result, finished).await?
        }
        Err(EffectFailure::Retry(error)) => {
            let delay = u128::from(outbox_retry_delay(P::attempts(row))) * 1_000;
            let result = P::retry(error, outbox_deadline(finished, delay));
            port.finish(&claim, result, finished).await?
        }
        Err(EffectFailure::Permanent(error)) => {
            port.finish(&claim, P::dead_letter(error), finished).await?
        }
        Err(EffectFailure::CustodyLost) => return Ok(None),
    };
    P::completed(&claim, started, finished, &outcome);
    Ok(
        outbox_settlement_elapsed(P::settled(outcome), started, finished)
            .map(Duration::from_millis),
    )
}

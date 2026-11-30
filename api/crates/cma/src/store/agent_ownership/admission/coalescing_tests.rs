use super::super::coalescing::{ChallengeResult, ChallengeTrace};
use super::super::{AgentId, OwnershipError, OwnershipLease};
use super::*;
use layer2_core::agent_ownership::RenewalBatch;
use tokio::sync::oneshot;

fn token(agent: &str, epoch: u64) -> OwnershipToken {
    OwnershipToken {
        agent_id: AgentId(agent.into()),
        instance_id: "member".into(),
        epoch,
        protocol: 1,
    }
}

fn challenge(
    token: &OwnershipToken,
    cutoff: Instant,
) -> (RenewalRequest, oneshot::Receiver<ChallengeResult>) {
    let trace = ChallengeTrace::new(token, Instant::now(), cutoff);
    let (reply, result) = oneshot::channel();
    (
        RenewalRequest::Challenge(ChallengeWaiter::new(trace, reply)),
        result,
    )
}

fn leases(tokens: &[OwnershipToken]) -> Vec<OwnershipLease> {
    tokens
        .iter()
        .map(|token| OwnershipLease {
            token: token.clone(),
            expires_at_ms: 15_000,
        })
        .collect()
}

#[tokio::test(start_paused = true)]
async fn covering_batch_borrows_the_first_covered_singleton_turn_in_either_enqueue_order() {
    for batch_first in [false, true] {
        let gate = Arc::new(MemberAdmission::with_deadline_ordering(
            "member".into(),
            true,
        ));
        let now = Instant::now();
        let first_cutoff = now + Duration::from_millis(800);
        let later_cutoff = now + Duration::from_millis(900);
        let batch_cutoff = now + Duration::from_millis(1_400);
        let first_token = token("first", 9);
        let later_token = token("later", 13);
        let tokens = Arc::from([first_token.clone(), later_token.clone(), token("idle", 14)]);
        let (first, first_reply) = challenge(&first_token, first_cutoff);
        let (later, later_reply) = challenge(&later_token, later_cutoff);
        let (unrelated, mut unrelated_reply) = challenge(&token("first", 10), later_cutoff);
        let held = gate.acquire(batch_cutoff, false).await.unwrap();
        let batch = gate.acquire_request(
            batch_cutoff,
            batch_cutoff,
            WriteClass::RenewalBatch,
            RenewalRequest::Batch(Arc::clone(&tokens)),
        );
        let first =
            gate.acquire_request(first_cutoff, first_cutoff, WriteClass::Maintenance, first);
        let later =
            gate.acquire_request(later_cutoff, later_cutoff, WriteClass::Maintenance, later);
        let unrelated = gate.acquire_request(
            later_cutoff,
            later_cutoff,
            WriteClass::Maintenance,
            unrelated,
        );
        tokio::pin!(first, later, unrelated, batch);
        if batch_first {
            assert!(futures_util::poll!(&mut batch).is_pending());
        }
        assert!(futures_util::poll!(&mut first).is_pending());
        assert!(futures_util::poll!(&mut later).is_pending());
        assert!(futures_util::poll!(&mut unrelated).is_pending());
        if !batch_first {
            assert!(futures_util::poll!(&mut batch).is_pending());
        }
        drop(held);
        assert!(futures_util::poll!(&mut first).is_pending());
        let mut batch = batch.await.unwrap();
        let participants = batch.take_challenges();
        assert_eq!(participants.len(), 2);
        for participant in participants {
            participant.finish(&Ok(RenewalBatch::Committed(leases(&tokens))));
        }
        assert_eq!(
            first_reply.await.unwrap().unwrap().unwrap().token,
            first_token
        );
        assert_eq!(
            later_reply.await.unwrap().unwrap().unwrap().token,
            later_token
        );
        assert!(futures_util::poll!(&mut unrelated_reply).is_pending());
        drop(batch);
        assert!(unrelated.await.is_ok());
        assert!(unrelated_reply.await.is_err());
    }
}

#[tokio::test(start_paused = true)]
async fn urgent_heartbeat_and_drain_keep_their_turns_over_a_covering_batch() {
    let gate = Arc::new(MemberAdmission::with_deadline_ordering(
        "member".into(),
        true,
    ));
    let now = Instant::now();
    let heartbeat_eligibility = now + Duration::from_millis(80);
    let heartbeat_cutoff = heartbeat_eligibility + Duration::from_millis(251);
    let drain_cutoff = now + Duration::from_millis(100);
    let challenge_cutoff = now + Duration::from_millis(200);
    let batch_cutoff = now + Duration::from_millis(410);
    let matching = token("matching", 13);
    let (request, _reply) = challenge(&matching, challenge_cutoff);
    let held = gate.acquire(batch_cutoff, false).await.unwrap();
    let batch = gate.acquire_request(
        batch_cutoff,
        batch_cutoff,
        WriteClass::RenewalBatch,
        RenewalRequest::Batch(Arc::from([matching])),
    );
    let challenge = gate.acquire_request(
        challenge_cutoff,
        challenge_cutoff,
        WriteClass::Maintenance,
        request,
    );
    let heartbeat = gate.acquire_before(
        heartbeat_cutoff,
        heartbeat_eligibility,
        WriteClass::Maintenance,
    );
    let drain = gate.acquire(drain_cutoff, true);
    tokio::pin!(batch, challenge, heartbeat, drain);
    assert!(futures_util::poll!(&mut batch).is_pending());
    assert!(futures_util::poll!(&mut challenge).is_pending());
    assert!(futures_util::poll!(&mut heartbeat).is_pending());
    assert!(futures_util::poll!(&mut drain).is_pending());
    drop(held);
    assert!(futures_util::poll!(&mut batch).is_pending());
    assert!(futures_util::poll!(&mut drain).is_pending());
    drop(heartbeat.await.unwrap());
    assert!(futures_util::poll!(&mut batch).is_pending());
    drop(drain.await.unwrap());
    assert_eq!(batch.await.unwrap().take_challenges().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn detached_short_waiter_and_a_post_dispatch_challenge_are_independent() {
    let gate = Arc::new(MemberAdmission::with_deadline_ordering(
        "member".into(),
        true,
    ));
    let now = Instant::now();
    let short_cutoff = now + Duration::from_millis(75);
    let long_cutoff = now + Duration::from_millis(700);
    let batch_cutoff = now + Duration::from_millis(1_400);
    let short_token = token("first", 9);
    let long_token = token("later", 13);
    let tokens: Arc<[OwnershipToken]> = Arc::from([short_token.clone(), long_token.clone()]);
    let (short, short_reply) = challenge(&short_token, short_cutoff);
    let (long, long_reply) = challenge(&long_token, long_cutoff);
    let held = gate.acquire(batch_cutoff, false).await.unwrap();
    let short = gate.acquire_request(short_cutoff, short_cutoff, WriteClass::Maintenance, short);
    let long = gate.acquire_request(long_cutoff, long_cutoff, WriteClass::Maintenance, long);
    let batch = gate.acquire_request(
        batch_cutoff,
        batch_cutoff,
        WriteClass::RenewalBatch,
        RenewalRequest::Batch(Arc::clone(&tokens)),
    );
    tokio::pin!(short, long, batch);
    assert!(futures_util::poll!(&mut short).is_pending());
    assert!(futures_util::poll!(&mut long).is_pending());
    assert!(futures_util::poll!(&mut batch).is_pending());
    drop(held);
    let mut batch = batch.await.unwrap();
    let participants = batch.take_challenges();
    assert_eq!(participants.len(), 2);
    let (late, mut late_reply) = challenge(&long_token, batch_cutoff);
    let late = gate.acquire_request(batch_cutoff, batch_cutoff, WriteClass::Maintenance, late);
    tokio::pin!(late);
    assert!(futures_util::poll!(&mut late).is_pending());
    tokio::time::advance(Duration::from_millis(76)).await;
    assert!(short.await.is_err());
    drop(short_reply);
    for participant in participants {
        participant.finish(&Ok(RenewalBatch::Committed(leases(&tokens))));
    }
    assert_eq!(
        long_reply.await.unwrap().unwrap().unwrap().token,
        long_token
    );
    assert!(futures_util::poll!(&mut late).is_pending());
    assert!(futures_util::poll!(&mut late_reply).is_pending());
    drop(batch);
    assert!(late.await.is_ok());
    assert!(late_reply.await.is_err());
}

#[tokio::test(start_paused = true)]
async fn only_exact_acknowledged_commit_returns_a_lease_and_partial_abort_allows_fallback() {
    let exact = token("agent", 13);
    let cutoff = Instant::now() + Duration::from_secs(1);
    for (txn, expected) in [
        (
            Ok(RenewalBatch::Committed(leases(&[token("agent", 14)]))),
            Err(OwnershipError::Stale),
        ),
        (
            Err(OwnershipError::Unavailable("lost commit reply".into())),
            Err(OwnershipError::Unavailable("lost commit reply".into())),
        ),
        (Ok(RenewalBatch::PartialMatchAborted), Ok(None)),
    ] {
        let (RenewalRequest::Challenge(waiter), reply) = challenge(&exact, cutoff) else {
            unreachable!()
        };
        waiter.finish(&txn);
        assert_eq!(reply.await.unwrap(), expected);
    }
}

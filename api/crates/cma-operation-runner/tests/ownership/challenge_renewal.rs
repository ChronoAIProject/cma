use cma_operation_runner::agent_ownership::{
    challenge_renewal::{ChallengeStore, Challenges, Receipt},
    challenge_rules::{challenge_joins, challenge_reply, peer_position, ChallengeReply},
    member_admission::MemberPermit,
    OwnershipError, OwnershipLease, OwnershipToken, RenewalBatch, PROTOCOL_VERSION,
};
use cma_types::AgentId;
use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::Notify;
use tokio::time::{error::Elapsed, Instant};

#[test]
fn a_challenge_joins_only_a_write_that_ends_in_time() {
    assert!(challenge_joins(0, "a", "b", false));
    assert!(challenge_joins(-1, "a", "b", false));
    assert!(!challenge_joins(1, "a", "b", false));
    assert!(!challenge_joins(0, "a", "a", false));
    assert!(!challenge_joins(0, "a", "b", true));
}

fn token(agent: &str) -> OwnershipToken {
    OwnershipToken {
        agent_id: AgentId(agent.into()),
        instance_id: "member".into(),
        epoch: 7,
        protocol: PROTOCOL_VERSION,
    }
}

fn lease(token: &OwnershipToken, expires_at_ms: i64) -> OwnershipLease {
    OwnershipLease {
        token: token.clone(),
        expires_at_ms,
    }
}

type Settled = Result<Result<RenewalBatch, OwnershipError>, OwnershipError>;

struct Store {
    admit: Notify,
    settle: fn(&[OwnershipToken]) -> Settled,
    together: Mutex<Vec<Vec<OwnershipToken>>>,
    alone: Mutex<Vec<OwnershipToken>>,
}

impl Store {
    fn new(settle: fn(&[OwnershipToken]) -> Settled) -> Self {
        Self {
            admit: Notify::new(),
            settle,
            together: Mutex::default(),
            alone: Mutex::default(),
        }
    }
}

impl ChallengeStore for Store {
    async fn admit_renewal(
        &self,
        _: &str,
        until: Instant,
    ) -> Result<Option<MemberPermit>, Elapsed> {
        tokio::time::timeout_at(until, self.admit.notified())
            .await
            .map(|()| None)
    }

    async fn renew_alone(&self, token: &OwnershipToken, _: Instant) -> Receipt {
        self.alone.lock().unwrap().push(token.clone());
        Ok(Some(lease(token, 1)))
    }

    async fn renew_together(
        &self,
        tokens: &[OwnershipToken],
        _: Instant,
        _: Option<MemberPermit>,
    ) -> Settled {
        self.together.lock().unwrap().push(tokens.to_vec());
        (self.settle)(tokens)
    }
}

async fn three(store: &Store) -> [Receipt; 3] {
    let challenges = Challenges::default();
    let until = Instant::now() + Duration::from_secs(1);
    let mut writers =
        ["a", "b", "c"].map(|agent| Box::pin(challenges.renew(store, token(agent), until)));
    for writer in &mut writers {
        assert!(futures_util::poll!(writer).is_pending());
    }
    store.admit.notify_one();
    let [a, b, c] = writers;
    let (a, b, c) = tokio::join!(a, b, c);
    [a, b, c]
}

#[tokio::test(start_paused = true)]
async fn one_write_answers_every_waiting_challenge() {
    assert_eq!(challenge_reply(Ok(Some(2)), 1), ChallengeReply::Lease);
    assert_eq!(challenge_reply(Ok(Some(1)), 1), ChallengeReply::Unanswered);
    assert_eq!(challenge_reply(Ok(None), 0), ChallengeReply::RetryAlone);
    assert_eq!(challenge_reply(Err(()), 0), ChallengeReply::Refused);

    let store = Store::new(|tokens| {
        let leases = tokens.iter().zip(10..).map(|(token, at)| lease(token, at));
        Ok(Ok(RenewalBatch::Committed(leases.collect())))
    });
    let receipts = three(&store).await;
    for ((agent, at), receipt) in ["a", "b", "c"].into_iter().zip(10..).zip(receipts) {
        assert_eq!(receipt, Ok(Some(lease(&token(agent), at))));
    }
    assert_eq!(
        *store.together.lock().unwrap(),
        [["a", "b", "c"].map(token).to_vec()]
    );
    assert!(store.alone.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_cancelled_challenge_takes_no_lease_position() {
    assert_eq!(peer_position(true, 0), None);
    assert_eq!(peer_position(false, 0), Some(1));
    assert_eq!(peer_position(false, 1), Some(2));
    assert_eq!(peer_position(false, usize::MAX), None);

    let store = Store::new(|tokens| {
        let leases = tokens.iter().zip(10..).map(|(token, at)| lease(token, at));
        Ok(Ok(RenewalBatch::Committed(leases.collect())))
    });
    let challenges = Challenges::default();
    let until = Instant::now() + Duration::from_secs(1);
    let [mut a, mut b, mut c] =
        ["a", "b", "c"].map(|agent| Box::pin(challenges.renew(&store, token(agent), until)));
    for writer in [&mut a, &mut b, &mut c] {
        assert!(futures_util::poll!(writer).is_pending());
    }
    drop(b);
    store.admit.notify_one();
    let (a, c) = tokio::join!(a, c);
    assert_eq!(a, Ok(Some(lease(&token("a"), 10))));
    assert_eq!(c, Ok(Some(lease(&token("c"), 11))));
    assert_eq!(
        *store.together.lock().unwrap(),
        [["a", "c"].map(token).to_vec()]
    );
    assert!(store.alone.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_first_challenge_cancelled_before_admission_frees_its_peers() {
    let store = Store::new(|_| unreachable!("no shared write without its first challenge"));
    let challenges = Challenges::default();
    let until = Instant::now() + Duration::from_secs(1);
    let [mut a, mut b, mut c] =
        ["a", "b", "c"].map(|agent| Box::pin(challenges.renew(&store, token(agent), until)));
    for writer in [&mut a, &mut b, &mut c] {
        assert!(futures_util::poll!(writer).is_pending());
    }
    drop(a);
    let (b, c) = tokio::join!(b, c);
    assert_eq!(b, Ok(Some(lease(&token("b"), 1))));
    assert_eq!(c, Ok(Some(lease(&token("c"), 1))));
    assert_eq!(*store.alone.lock().unwrap(), ["b", "c"].map(token));
}

#[tokio::test(start_paused = true)]
async fn an_aborted_write_sends_each_challenge_to_its_own_renewal() {
    let store = Store::new(|_| Ok(Ok(RenewalBatch::PartialMatchAborted)));
    for (agent, receipt) in ["a", "b", "c"].into_iter().zip(three(&store).await) {
        assert_eq!(receipt, Ok(Some(lease(&token(agent), 1))));
    }
    assert_eq!(store.alone.lock().unwrap().len(), 3);
}

#[tokio::test(start_paused = true)]
async fn a_failed_write_refuses_every_challenge() {
    let store = Store::new(|_| Ok(Err(OwnershipError::Stale)));
    for receipt in three(&store).await {
        assert_eq!(receipt, Err(OwnershipError::Stale));
    }
    assert!(store.alone.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_unformed_or_short_write_leaves_the_peers_without_a_grant() {
    let unformed = Store::new(|_| Err(OwnershipError::Invalid("set".into())));
    let [first, peers @ ..] = three(&unformed).await;
    assert_eq!(first, Err(OwnershipError::Invalid("set".into())));
    for peer in peers {
        assert!(matches!(peer, Err(OwnershipError::Unavailable(_))));
    }

    let empty = Store::new(|_| Ok(Ok(RenewalBatch::Committed(Vec::new()))));
    let [first, peers @ ..] = three(&empty).await;
    assert_eq!(first, Err(OwnershipError::Stale));
    for peer in peers {
        assert!(matches!(peer, Err(OwnershipError::Unavailable(_))));
    }
    assert!(empty.alone.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_elapsed_admission_returns_no_grant_and_frees_the_peers() {
    let store = Store::new(|_| unreachable!("no write without admission"));
    let challenges = Challenges::default();
    let start = Instant::now();
    let until = start + Duration::from_millis(50);
    let mut first = Box::pin(challenges.renew(&store, token("a"), until));
    let mut peer =
        Box::pin(challenges.renew(&store, token("b"), until + Duration::from_millis(50)));
    assert!(futures_util::poll!(&mut first).is_pending());
    assert!(futures_util::poll!(&mut peer).is_pending());
    assert_eq!(first.await, Ok(None));
    assert_eq!(peer.await, Ok(Some(lease(&token("b"), 1))));
}

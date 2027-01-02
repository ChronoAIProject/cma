//! Share a member write only among challenges already waiting for that write.

use super::challenge_rules::{challenge_joins, challenge_reply, peer_position, ChallengeReply};
use super::member_admission::MemberPermit;
use super::{remaining_ns, OwnershipError, OwnershipLease, OwnershipToken, RenewalBatch};
use cma_types::AgentId;
use std::collections::BTreeMap;
use std::future::Future;
use std::sync::{Arc, Mutex, Weak};
use tokio::sync::oneshot;
use tokio::time::{error::Elapsed, timeout_at, Instant};

pub type Receipt = Result<Option<OwnershipLease>, OwnershipError>;
type Reply = oneshot::Sender<Receipt>;

/// The store writes that one or several challenges need.
pub trait ChallengeStore: Sync {
    fn admit_renewal(
        &self,
        instance: &str,
        until: Instant,
    ) -> impl Future<Output = Result<Option<MemberPermit>, Elapsed>> + Send;

    fn renew_alone(
        &self,
        token: &OwnershipToken,
        until: Instant,
    ) -> impl Future<Output = Receipt> + Send;

    /// The outer error means that these tokens cannot form one write.
    fn renew_together(
        &self,
        tokens: &[OwnershipToken],
        until: Instant,
        permit: Option<MemberPermit>,
    ) -> impl Future<Output = Result<Result<RenewalBatch, OwnershipError>, OwnershipError>> + Send;
}

#[derive(Default)]
pub struct Challenges(Mutex<Weak<Mutex<Waiting>>>);

struct Waiting {
    until: Instant,
    first: AgentId,
    peers: BTreeMap<AgentId, (OwnershipToken, Reply)>,
}

impl Drop for Waiting {
    // formal: core — Answer every remaining peer as after a confirmed abort, because nothing was written. | tokio oneshot channels | A peer leaves this map before its write starts. | agent_ownership::challenge_rules::challenge_reply
    fn drop(&mut self) {
        // Only peers still waiting for admission can retry if the first
        // receiver disappears. Once admitted their senders move to the write.
        let unwritten = Ok(RenewalBatch::PartialMatchAborted);
        for (_, reply) in std::mem::take(&mut self.peers).into_values() {
            if let Some(receipt) = receipt(&unwritten, 0) {
                let _ = reply.send(receipt);
            }
        }
    }
}

enum Admission {
    First(Arc<Mutex<Waiting>>),
    Joined(oneshot::Receiver<Receipt>),
    Separate,
}

// formal: no decision — Describe an unavailable renewal by the original error text.
fn unavailable(error: impl std::fmt::Display) -> OwnershipError {
    OwnershipError::Unavailable(error.to_string())
}

// formal: core — Pick this position's receipt from the settled write. | OwnershipLease and OwnershipError | The leases keep the order of the written tokens. | agent_ownership::challenge_rules::challenge_reply
fn receipt(settled: &Result<RenewalBatch, OwnershipError>, position: usize) -> Option<Receipt> {
    let committed = match settled {
        Ok(RenewalBatch::Committed(leases)) => Ok(Some(leases.len())),
        Ok(RenewalBatch::PartialMatchAborted) => Ok(None),
        Err(_) => Err(()),
    };
    match (challenge_reply(committed, position), settled) {
        (ChallengeReply::Lease, Ok(RenewalBatch::Committed(leases))) => {
            leases.get(position).cloned().map(|lease| Ok(Some(lease)))
        }
        // Only a confirmed abort allows independent retries. One stale
        // epoch must not revoke an unrelated receiver.
        (ChallengeReply::RetryAlone, _) => Some(Ok(None)),
        (ChallengeReply::Refused, Err(error)) => Some(Err(error.clone())),
        _ => None,
    }
}

// formal: core — Take the waiting peers, write the first challenge first and pair every peer with the position from peer_position. | mutex and tokio oneshot channels | A closed channel means that the peer's caller has gone. | agent_ownership::challenge_rules::peer_position
fn written_challenges(
    first: OwnershipToken,
    waiting: &Mutex<Waiting>,
) -> (Vec<OwnershipToken>, Vec<(usize, Reply)>) {
    let mut group = waiting.lock().unwrap();
    let peers = std::mem::take(&mut group.peers);
    drop(group);
    let mut tokens = vec![first];
    let mut replies = Vec::new();
    for (peer, reply) in peers.into_values() {
        if let Some(position) = peer_position(reply.is_closed(), replies.len()) {
            tokens.push(peer);
            replies.push((position, reply));
        }
    }
    (tokens, replies)
}

impl Challenges {
    // formal: core — Join the write that still waits for admission, open a new one, or renew alone. | mutex and Weak | The locks cover the lookup and the new peer. | agent_ownership::challenge_rules::challenge_joins
    fn enqueue(&self, token: &OwnershipToken, until: Instant) -> Admission {
        let mut pending = self.0.lock().unwrap();
        if let Some(waiting) = pending.upgrade() {
            let mut group = waiting.lock().unwrap();
            if !challenge_joins(
                remaining_ns(group.until, until),
                group.first.as_str(),
                token.agent_id.as_str(),
                group.peers.contains_key(&token.agent_id),
            ) {
                return Admission::Separate;
            }
            let (reply, received) = oneshot::channel();
            group
                .peers
                .insert(token.agent_id.clone(), (token.clone(), reply));
            return Admission::Joined(received);
        }
        let waiting = Arc::new(Mutex::new(Waiting {
            until,
            first: token.agent_id.clone(),
            peers: BTreeMap::new(),
        }));
        *pending = Arc::downgrade(&waiting);
        Admission::First(waiting)
    }

    // formal: core — Write this challenge first and each waiting peer at the position from peer_position, then send every sender the receipt of its own position. | tokio channels, timeouts and the ChallengeStore write | The store returns the leases in the order of the written tokens. | agent_ownership::challenge_rules::peer_position
    pub async fn renew<S: ChallengeStore>(
        &self,
        store: &S,
        token: OwnershipToken,
        until: Instant,
    ) -> Receipt {
        let waiting = match self.enqueue(&token, until) {
            Admission::Separate => return store.renew_alone(&token, until).await,
            Admission::Joined(reply) => {
                let result = timeout_at(until, reply)
                    .await
                    .map_err(unavailable)?
                    .map_err(unavailable)?;
                return match result {
                    Ok(None) => store.renew_alone(&token, until).await,
                    other => other,
                };
            }
            Admission::First(waiting) => waiting,
        };
        let permit = store.admit_renewal(&token.instance_id, until).await;
        // Close before opening a session. A later challenge must get a later grant.
        *self.0.lock().unwrap() = Weak::new();
        let Ok(permit) = permit else {
            return Ok(None);
        };
        let (tokens, replies) = written_challenges(token.clone(), &waiting);
        let settled = store.renew_together(&tokens, until, permit).await?;
        for (position, reply) in replies {
            if let Some(receipt) = receipt(&settled, position) {
                let _ = reply.send(receipt);
            }
        }
        match receipt(&settled, 0) {
            Some(Ok(None)) => store.renew_alone(&token, until).await,
            Some(own) => own,
            None => Err(OwnershipError::Stale),
        }
    }
}

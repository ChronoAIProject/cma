//! Share a member write only among challenges already waiting for that write.
use super::*;
use std::sync::{Arc, Mutex, Weak};
use tokio::sync::oneshot;

type Receipt = Result<Option<OwnershipLease>, OwnershipError>;
type Reply = oneshot::Sender<Receipt>;

#[derive(Default)]
pub(in super::super) struct Challenges(Mutex<Weak<Mutex<Waiting>>>);

struct Waiting {
    until: Instant,
    first: AgentId,
    peers: BTreeMap<AgentId, (OwnershipToken, Reply)>,
}

impl Drop for Waiting {
    fn drop(&mut self) {
        // Only peers still waiting for admission can retry if the first
        // receiver disappears. Once admitted their senders move to the write.
        for (_, reply) in std::mem::take(&mut self.peers).into_values() {
            let _ = reply.send(Ok(None));
        }
    }
}

enum Admission {
    First(Arc<Mutex<Waiting>>),
    Joined(oneshot::Receiver<Receipt>),
    Separate,
}

impl Challenges {
    fn enqueue(&self, token: &OwnershipToken, until: Instant) -> Admission {
        let mut pending = self.0.lock().unwrap();
        if let Some(waiting) = pending.upgrade() {
            let mut group = waiting.lock().unwrap();
            if group.until > until
                || group.first == token.agent_id
                || group.peers.contains_key(&token.agent_id)
            {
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

    pub(in super::super) async fn renew(
        &self,
        store: &MongoAgentOwnership,
        token: OwnershipToken,
        until: Instant,
    ) -> Receipt {
        let waiting = match self.enqueue(&token, until) {
            Admission::Separate => return store.renew_owner_until(&token, Some(until)).await,
            Admission::Joined(reply) => {
                let result = tokio::time::timeout_at(until, reply)
                    .await
                    .map_err(unavailable)?
                    .map_err(unavailable)?;
                return match result {
                    Ok(None) => store.renew_owner_until(&token, Some(until)).await,
                    other => other,
                };
            }
            Admission::First(waiting) => waiting,
        };
        let permit = store
            .admit_member_write(&token.instance_id, until, "renew")
            .await;
        // Close before opening a session. A later challenge must get a later grant.
        *self.0.lock().unwrap() = Weak::new();
        let Ok(permit) = permit else {
            return Ok(None);
        };
        let peers = std::mem::take(&mut waiting.lock().unwrap().peers);
        let mut tokens = vec![token.clone()];
        let mut replies = Vec::new();
        for (peer, reply) in peers.into_values() {
            if !reply.is_closed() {
                tokens.push(peer);
                replies.push(reply);
            }
        }
        let set = RenewalSet::new(&tokens)?;
        let mut diagnostic = RenewalDiagnostic::for_batch(&tokens);
        let result = tokio::time::timeout_at(
            until,
            store.renew_batch_with_retry(&set, &mut diagnostic, until, permit),
        )
        .await;
        match finalize_batch_renewal(result, &mut diagnostic) {
            Ok(RenewalBatch::Committed(leases)) => {
                let mut leases = leases.into_iter();
                let first = leases.next().ok_or(OwnershipError::Stale)?;
                for (reply, lease) in replies.into_iter().zip(leases) {
                    let _ = reply.send(Ok(Some(lease)));
                }
                Ok(Some(first))
            }
            Ok(RenewalBatch::PartialMatchAborted) => {
                // Only a confirmed abort allows independent retries. One stale
                // epoch must not revoke an unrelated receiver.
                for reply in replies {
                    let _ = reply.send(Ok(None));
                }
                store.renew_owner_until(&token, Some(until)).await
            }
            Err(error) => {
                for reply in replies {
                    let _ = reply.send(Err(error.clone()));
                }
                Err(error)
            }
        }
    }
}

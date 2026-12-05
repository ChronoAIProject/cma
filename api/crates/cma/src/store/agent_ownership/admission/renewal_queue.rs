use super::{ChallengeWaiter, DeadlineQueue, Instant, QueueKey, RenewalRequest};

impl DeadlineQueue {
    pub(super) fn select(&mut self, now: Instant) -> Option<(QueueKey, Instant)> {
        let (first, wake_at) = self.next(now)?;
        let Some(RenewalRequest::Challenge(challenge)) = self.renewals.get(&first) else {
            return Some((first, wake_at));
        };
        if challenge.reply.is_closed() || !challenge.trace.is_live(now) {
            return Some((first, wake_at));
        }
        // Choose the normal winner first. A batch may borrow a challenge's
        // turn only when it can renew that complete token in the same write.
        let covering_batch = self.renewals.iter().find_map(|(key, request)| {
            let RenewalRequest::Batch(tokens) = request else {
                return None;
            };
            tokens.contains(&challenge.trace.token).then_some(*key)
        });
        match covering_batch {
            Some(batch) => Some((batch, wake_at.min(self.waiters[&batch]))),
            None => Some((first, wake_at)),
        }
    }

    pub(super) fn take_covered_challenges(
        &mut self,
        key: QueueKey,
        now: Instant,
    ) -> Vec<ChallengeWaiter> {
        let Some(RenewalRequest::Batch(tokens)) = self.renewals.get(&key) else {
            return Vec::new();
        };
        let covered: Vec<_> = self
            .renewals
            .iter()
            .filter_map(|(key, request)| match request {
                RenewalRequest::Challenge(waiter)
                    if waiter.trace.is_live(now)
                        && !waiter.reply.is_closed()
                        && tokens.contains(&waiter.trace.token) =>
                {
                    Some(*key)
                }
                _ => None,
            })
            .collect();
        covered
            .into_iter()
            .map(|key| {
                let Some(RenewalRequest::Challenge(waiter)) = self.renewals.remove(&key) else {
                    unreachable!("covered challenge was selected under the queue lock");
                };
                self.remove(key);
                waiter
            })
            .collect()
    }
}

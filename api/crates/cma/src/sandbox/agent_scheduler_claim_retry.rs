//! One local retry for a known-aborted Workspace wait claim.
use super::*;

const MAX_RETAINED: usize = 1024;

#[derive(Clone, Copy)]
pub(super) struct ClaimRetry {
    pub(super) revision: u64,
    pub(super) failed_attempt_id: Uuid,
    pub(super) submitted_at: Instant,
    ready_at: Instant,
}

struct Retained {
    retry: ClaimRetry,
    pending: bool,
}

#[derive(Default)]
pub(super) struct ClaimRetries(HashMap<AgentId, Retained>);

impl ClaimRetries {
    pub(super) fn submit(&mut self, id: &AgentId, revision: u64, failed_attempt_id: Uuid) {
        if self
            .0
            .get(id)
            .is_some_and(|entry| entry.retry.revision >= revision)
        {
            return;
        }
        // Retain a spent revision even while its retry is running. Ordinary
        // discovery remains available if every entry is occupied.
        if !self.0.contains_key(id) && self.0.len() == MAX_RETAINED {
            return;
        }
        let submitted_at = Instant::now();
        let jitter = u64::from(failed_attempt_id.as_bytes()[0]) % 151;
        let retry = ClaimRetry {
            revision,
            failed_attempt_id,
            submitted_at,
            ready_at: submitted_at + Duration::from_millis(100 + jitter),
        };
        self.0.insert(
            id.clone(),
            Retained {
                retry,
                pending: true,
            },
        );
    }

    pub(super) fn finish(&mut self, id: &AgentId) {
        self.0.remove(id);
    }

    pub(super) fn pending(&self, id: &AgentId) -> bool {
        self.0.get(id).is_some_and(|entry| entry.pending)
    }

    pub(super) fn next(&self) -> Option<Instant> {
        self.0
            .values()
            .filter(|entry| entry.pending)
            .map(|entry| entry.retry.ready_at)
            .min()
    }

    pub(super) fn take_due(&mut self) -> Option<(AgentId, ClaimRetry)> {
        let (id, entry) = self
            .0
            .iter_mut()
            .filter(|(_, entry)| entry.pending && entry.retry.ready_at <= Instant::now())
            .min_by_key(|(_, entry)| entry.retry.ready_at)?;
        entry.pending = false;
        Some((id.clone(), entry.retry))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn workspace_wait_claim_retry_keeps_spent_revision_when_the_table_is_full() {
        let first = AgentId("agt_first".into());
        let extra = AgentId("agt_extra".into());
        let mut retries = ClaimRetries::default();
        retries.submit(&first, 7, Uuid::nil());
        tokio::time::advance(Duration::from_millis(100)).await;
        let (id, retry) = retries.take_due().unwrap();
        assert_eq!((id, retry.revision), (first.clone(), 7));

        for index in 1..MAX_RETAINED {
            retries.submit(&AgentId(format!("agt_{index}")), 7, Uuid::nil());
        }
        retries.submit(&extra, 7, Uuid::nil());
        assert!(!retries.pending(&extra));

        // The ordinary sweep rediscovers the first Agent and exhausts its
        // claim again. It still cannot schedule another retry at revision 7.
        retries.submit(&first, 7, Uuid::nil());
        assert!(!retries.pending(&first));

        retries.finish(&first);
        retries.submit(&extra, 7, Uuid::nil());
        assert!(retries.pending(&extra));
    }
}

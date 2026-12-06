//! One local retry for a known-aborted Workspace wait claim.
use std::collections::BTreeMap;
use std::ops::Bound::{Excluded, Unbounded};

use super::*;

const MAX_RETAINED: usize = 1024;
const REAP_BATCH: usize = 16;
const REAP_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub(super) struct ClaimRetry {
    candidate: Candidate,
    pub(super) revision: u64,
    pub(super) failed_attempt_id: Uuid,
    pub(super) submitted_at: Instant,
    ready_at: Instant,
}

struct Retained {
    retry: ClaimRetry,
    pending: bool,
}

pub(super) struct SpentRetry {
    id: AgentId,
    revision: u64,
}

#[derive(Default)]
pub(super) struct ClaimRetries {
    entries: BTreeMap<AgentId, Retained>,
    reap_cursor: Option<AgentId>,
    reap_after: Option<Instant>,
    pub(super) reaping: bool,
}

impl ClaimRetries {
    pub(super) fn submit(&mut self, candidate: &Candidate, revision: u64, failed_attempt_id: Uuid) {
        let id = &candidate.id;
        if self
            .entries
            .get(id)
            .is_some_and(|entry| entry.retry.revision >= revision)
        {
            return;
        }
        // Retain a spent revision even while its retry is running. Ordinary
        // discovery remains available if every entry is occupied.
        if !self.entries.contains_key(id) && self.entries.len() == MAX_RETAINED {
            return;
        }
        let submitted_at = Instant::now();
        let jitter = u64::from(failed_attempt_id.as_bytes()[0]) % 151;
        let retry = ClaimRetry {
            candidate: candidate.clone(),
            revision,
            failed_attempt_id,
            submitted_at,
            ready_at: submitted_at + Duration::from_millis(100 + jitter),
        };
        self.entries.insert(
            id.clone(),
            Retained {
                retry,
                pending: true,
            },
        );
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.reap_cursor = None;
        self.reap_after = None;
    }

    pub(super) fn finish(&mut self, id: &AgentId) {
        self.entries.remove(id);
    }

    pub(super) fn pending(&self, id: &AgentId) -> bool {
        self.entries.get(id).is_some_and(|entry| entry.pending)
    }

    pub(super) fn next(&self) -> Option<Instant> {
        self.entries
            .values()
            .filter(|entry| entry.pending)
            .map(|entry| entry.retry.ready_at)
            .min()
    }

    pub(super) fn take_due(&mut self) -> Option<(AgentId, ClaimRetry)> {
        let (id, entry) = self
            .entries
            .iter_mut()
            .filter(|(_, entry)| entry.pending && entry.retry.ready_at <= Instant::now())
            .min_by_key(|(_, entry)| entry.retry.ready_at)?;
        entry.pending = false;
        Some((id.clone(), entry.retry.clone()))
    }

    fn spent_batch(&mut self, in_flight: &BTreeSet<AgentId>, now: Instant) -> Vec<SpentRetry> {
        if self.reaping
            || self.entries.len() < MAX_RETAINED
            || self.reap_after.is_some_and(|after| now < after)
        {
            return Vec::new();
        }

        let mut spent = Vec::new();
        let cursor = self.reap_cursor.as_ref();
        let after = cursor.map_or(Unbounded, Excluded);
        let following = self.entries.range::<AgentId, _>((after, Unbounded));
        let wrapped = cursor
            .into_iter()
            .flat_map(|id| self.entries.range::<AgentId, _>(..=id));
        for (id, entry) in following.chain(wrapped) {
            if !entry.pending && !in_flight.contains(id) {
                spent.push(SpentRetry {
                    id: id.clone(),
                    revision: entry.retry.revision,
                });
                if spent.len() == REAP_BATCH {
                    break;
                }
            }
        }
        self.reap_after = Some(now + REAP_INTERVAL);
        if let Some(last) = spent.last() {
            self.reap_cursor = Some(last.id.clone());
            self.reaping = true;
        }
        spent
    }

    pub(super) fn finish_reap(&mut self, superseded: Vec<SpentRetry>) {
        for spent in superseded {
            if self
                .entries
                .get(&spent.id)
                .is_some_and(|entry| !entry.pending && entry.retry.revision == spent.revision)
            {
                self.finish(&spent.id);
            }
        }
    }
}

impl ScheduledWork {
    pub(super) fn next_retry_wake(&self) -> Option<Instant> {
        self.has_execution_slot()
            .then(|| retry_wake::earliest_wake(self.claim_retries.next(), self.retry_wakes.next()))
            .flatten()
    }

    pub(super) fn reap_claim_retries(&mut self) {
        let Some(view) = self.refresh_placement() else {
            return;
        };
        let spent = self
            .claim_retries
            .spent_batch(&self.in_flight, Instant::now());
        if spent.is_empty() {
            return;
        }
        let routing = self.routing.clone();
        let worker = Arc::clone(&self.worker);
        let revision = view.placement_revision();
        let metadata = TaskMetadata::new(TaskKind::ClaimRetryReap(revision));
        let task = self.tasks.spawn(async move {
            if routing
                .snapshot(Instant::now())
                .is_none_or(|view| view.placement_revision() != revision)
            {
                return Ok(TaskOutput::ReapedClaimRetries(Vec::new()));
            }
            let checked = futures_util::future::join_all(spent.into_iter().map(|entry| {
                let worker = &worker;
                async move {
                    worker
                        .workspace_wait_retry_superseded(&entry.id, entry.revision)
                        .await
                        .then_some(entry)
                }
            }))
            .await;
            Ok(TaskOutput::ReapedClaimRetries(
                checked.into_iter().flatten().collect(),
            ))
        });
        self.kinds.insert(task.id(), metadata);
    }

    pub(super) fn fill_slots(&mut self) {
        let Some(view) = self.refresh_placement() else {
            return;
        };
        let scope = view.work_scope().expect("local placement");
        while self.has_execution_slot() {
            let (candidate, retry, bounded_retry) =
                if let Some((_, retry)) = self.claim_retries.take_due() {
                    (retry.candidate.clone(), Some(retry), None)
                } else if let Some(wake) = self.retry_wakes.take_due() {
                    (wake.candidate.clone(), None, Some(wake))
                } else {
                    let Some(candidate) = self.queued.pop_front() else {
                        break;
                    };
                    if self.claim_retries.pending(&candidate.id)
                        || self.retry_wakes.pending(&candidate.id)
                    {
                        continue;
                    }
                    (candidate, None, None)
                };
            if !scope.accepts(&candidate) || !self.in_flight.insert(candidate.id.clone()) {
                continue;
            }
            let worker = Arc::clone(&self.worker);
            let priority = self.reconciliation.clone();
            let routing = self.routing.clone();
            let mut metadata = TaskMetadata::new(TaskKind::Agent(candidate.clone()));
            if let Some(retry) = &retry {
                metadata.attempt = metadata
                    .attempt
                    .with_workspace_wait_revision(retry.revision);
            }
            let attempt = metadata.attempt.clone();
            let enqueued_at = self.enqueued_at;
            let discovery_id = self.queued_discovery_id;
            let task = self.tasks.spawn(async move {
                if !routing
                    .snapshot(Instant::now())
                    .and_then(|view| view.work_scope().map(|scope| scope.accepts(&candidate)))
                    .unwrap_or(false)
                {
                    return Ok(TaskOutput::Agent(ScheduleOutcome::Idle));
                }
                if let Some(retry) = retry {
                    diagnostics::claim_retry_started(&attempt, retry);
                } else if let Some(wake) = bounded_retry {
                    diagnostics::retry_wake_started(&attempt, wake);
                } else {
                    diagnostics::slot_started(&attempt, enqueued_at.elapsed(), discovery_id);
                }
                let _priority = priority.foreground();
                // The query and local queue confer no authority; claim using fresh time.
                worker
                    .run_one(&candidate, SystemTime::now(), &attempt, &routing)
                    .await
                    .map(TaskOutput::Agent)
            });
            self.kinds.insert(task.id(), metadata);
        }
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
        retries.submit(&fixture_candidate(first.clone(), 1), 7, Uuid::nil());
        tokio::time::advance(Duration::from_millis(100)).await;
        let (id, retry) = retries.take_due().unwrap();
        assert_eq!((id, retry.revision), (first.clone(), 7));

        for index in 1..MAX_RETAINED {
            retries.submit(
                &fixture_candidate(AgentId(format!("agt_{index}")), 1),
                7,
                Uuid::nil(),
            );
        }
        retries.submit(&fixture_candidate(extra.clone(), 1), 7, Uuid::nil());
        assert!(!retries.pending(&extra));

        // The ordinary sweep rediscovers the first Agent and exhausts its
        // claim again. It still cannot schedule another retry at revision 7.
        retries.submit(&fixture_candidate(first.clone(), 1), 7, Uuid::nil());
        assert!(!retries.pending(&first));

        retries.finish(&first);
        retries.submit(&fixture_candidate(extra.clone(), 1), 7, Uuid::nil());
        assert!(retries.pending(&extra));
    }

    #[tokio::test(start_paused = true)]
    async fn claim_retry_saturation_recovers_after_peers_advance_spent_agents() {
        use super::super::tests::Probe;
        use std::sync::atomic::Ordering;

        let probe = Arc::new(Probe::default());
        let mut work = ScheduledWork::new(
            probe.clone(),
            1,
            crate::background::BackgroundBudget::new(),
            DispatchRouting::fixture(),
        );
        let agent = |index| AgentId(format!("agt_{index:04}"));
        let fresh = agent(MAX_RETAINED);
        for index in 0..MAX_RETAINED {
            work.claim_retries
                .submit(&fixture_candidate(agent(index), 1), 7, Uuid::nil());
        }
        tokio::time::advance(Duration::from_millis(100)).await;
        for _ in 0..MAX_RETAINED {
            work.claim_retries
                .take_due()
                .expect("all attempts are spent");
        }
        work.claim_retries
            .submit(&fixture_candidate(fresh.clone(), 1), 7, Uuid::nil());
        assert!(!work.claim_retries.pending(&fresh));

        work.reap_claim_retries();
        let reap = work.tasks.join_next_with_id().await.unwrap();
        work.completed(reap, None);
        assert_eq!(
            probe.retry_revision_reads.load(Ordering::SeqCst),
            REAP_BATCH
        );
        work.claim_retries
            .submit(&fixture_candidate(fresh.clone(), 1), 7, Uuid::nil());
        assert!(
            !work.claim_retries.pending(&fresh),
            "failed reads retain the spent records"
        );

        // Peers finish after the local retries. These Agents never return to
        // this scheduler's due page. The second batch reaches them directly.
        probe.observed_retry_revisions.lock().unwrap().extend([
            (agent(REAP_BATCH), Some(7)),
            (agent(REAP_BATCH + 1), Some(8)),
            (agent(REAP_BATCH + 2), None),
        ]);
        work.reap_claim_retries();
        assert!(work.tasks.is_empty(), "the recheck is rate limited");
        tokio::time::advance(REAP_INTERVAL).await;
        work.reap_claim_retries();
        let reap = work.tasks.join_next_with_id().await.unwrap();
        work.completed(reap, None);
        assert_eq!(
            probe.retry_revision_reads.load(Ordering::SeqCst),
            2 * REAP_BATCH
        );

        work.claim_retries
            .submit(&fixture_candidate(agent(REAP_BATCH), 1), 7, Uuid::nil());
        assert!(!work.claim_retries.pending(&agent(REAP_BATCH)));
        work.claim_retries
            .submit(&fixture_candidate(fresh.clone(), 1), 7, Uuid::nil());
        assert!(work.claim_retries.pending(&fresh));
        assert!(!work
            .claim_retries
            .entries
            .contains_key(&agent(REAP_BATCH + 1)));
        assert!(!work
            .claim_retries
            .entries
            .contains_key(&agent(REAP_BATCH + 2)));
    }
}

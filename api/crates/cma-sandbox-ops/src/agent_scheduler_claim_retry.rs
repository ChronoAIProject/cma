//! One local retry for a known-aborted Workspace wait claim.
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound::{Excluded, Unbounded};
use std::time::Duration;

use layer2_core::{AgentId, agent_ownership::ScopedCandidate};
use tokio::time::Instant;
use uuid::Uuid;

use crate::operation_rules::direct_wakeup_index;
use crate::reconciliation_direct_update::instant_coordinate;
use crate::scheduler_retry_rules::{
    scheduler_retry_admission, scheduler_retry_delay, scheduler_retry_due, scheduler_retry_reap,
    scheduler_retry_reap_selection, scheduler_retry_reap_start,
};

const REAP_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub struct ClaimRetry {
    pub candidate: ScopedCandidate<AgentId>,
    pub revision: u64,
    pub failed_attempt_id: Uuid,
    pub submitted_at: Instant,
    ready_at: Instant,
}

struct Retained {
    retry: ClaimRetry,
    pending: bool,
}

pub struct SpentRetry {
    id: AgentId,
    revision: u64,
}

impl SpentRetry {
    // formal: no decision — Return the identity selected by the spent scan
    pub fn id(&self) -> &AgentId {
        &self.id
    }

    // formal: no decision — Return the exact revision selected by the spent scan
    pub fn revision(&self) -> u64 {
        self.revision
    }
}

#[derive(Default)]
pub struct ClaimRetries {
    entries: BTreeMap<AgentId, Retained>,
    reap_cursor: Option<AgentId>,
    reap_after: Option<Instant>,
    reaping: bool,
}

impl ClaimRetries {
    // formal: core — Read the exact retained Agent revision and apply the admitted revision and retry delay | scheduler_retry_rules::scheduler_retry_admission
    pub fn submit(
        &mut self,
        candidate: &ScopedCandidate<AgentId>,
        revision: u64,
        failed_attempt_id: Uuid,
    ) {
        let id = &candidate.id;
        let retained = self.entries.get(id).map(|entry| entry.retry.revision);
        // Retain a spent revision even while its retry is running. Ordinary
        // discovery remains available if every entry is occupied.
        if !scheduler_retry_admission(retained, revision, self.entries.len()) {
            return;
        }
        let submitted_at = Instant::now();
        let delay = scheduler_retry_delay(failed_attempt_id.as_bytes()[0]);
        let retry = ClaimRetry {
            candidate: candidate.clone(),
            revision,
            failed_attempt_id,
            submitted_at,
            ready_at: submitted_at + Duration::from_millis(delay),
        };
        self.entries.insert(
            id.clone(),
            Retained {
                retry,
                pending: true,
            },
        );
    }

    // formal: blocked — BTreeMap clearing and scan reset discard all local retry rows | scheduler_retry::retry_table_keeps_exact_due_and_reap_edges
    pub fn clear(&mut self) {
        self.entries.clear();
        self.reap_cursor = None;
        self.reap_after = None;
    }

    // formal: blocked — BTreeMap removal releases the exact selected entry | scheduler_retry::workspace_wait_claim_retry_keeps_spent_revision_when_the_table_is_full
    pub fn finish(&mut self, id: &AgentId) {
        self.entries.remove(id);
    }

    // formal: blocked — Exact lookup and pending projection through BTreeMap | scheduler_retry::retry_table_keeps_exact_due_and_reap_edges
    pub fn pending(&self, id: &AgentId) -> bool {
        self.entries.get(id).is_some_and(|entry| entry.pending)
    }

    // formal: blocked — Read the actual clock and ordered map, then select its earliest pending deadline with direct_wakeup_index | scheduler_retry::retry_table_keeps_exact_due_and_reap_edges
    pub fn next(&self) -> Option<Instant> {
        let origin = Instant::now();
        let pending: Vec<_> = self
            .entries
            .values()
            .filter(|entry| scheduler_retry_due(entry.pending, false))
            .map(|entry| entry.retry.ready_at)
            .collect();
        let ranks: Vec<_> = pending
            .iter()
            .map(|ready_at| instant_coordinate(*ready_at, origin))
            .collect();
        direct_wakeup_index(&ranks).map(|index| pending[index])
    }

    // formal: blocked — Sample each pending deadline and use direct_wakeup_index to spend the earliest due map key | scheduler_retry::retry_table_keeps_exact_due_and_reap_edges
    pub fn take_due(&mut self) -> Option<(AgentId, ClaimRetry)> {
        let origin = Instant::now();
        let due: Vec<_> = self
            .entries
            .iter()
            .filter_map(|(id, entry)| {
                let before_deadline = entry.pending && Instant::now() < entry.retry.ready_at;
                scheduler_retry_due(entry.pending, before_deadline)
                    .then(|| (id, instant_coordinate(entry.retry.ready_at, origin)))
            })
            .collect();
        let ranks: Vec<_> = due.iter().map(|(_, rank)| *rank).collect();
        let id = due[direct_wakeup_index(&ranks)?].0.clone();
        let entry = self
            .entries
            .get_mut(&id)
            .expect("selected retry is still retained");
        entry.pending = false;
        Some((id, entry.retry.clone()))
    }

    // formal: blocked — Traverse the ordered map ranges from the stored cursor. scheduler_retry_reap_start and scheduler_retry_reap_selection choose the bounded spent page | scheduler_retry::retry_table_keeps_exact_due_and_reap_edges
    pub fn spent_batch(&mut self, in_flight: &BTreeSet<AgentId>, now: Instant) -> Vec<SpentRetry> {
        if !scheduler_retry_reap_start(
            self.reaping,
            self.entries.len(),
            self.reap_after.is_some_and(|after| now < after),
        ) {
            return Vec::new();
        }

        let cursor = self.reap_cursor.as_ref();
        let after = cursor.map_or(Unbounded, Excluded);
        let following = self.entries.range::<AgentId, _>((after, Unbounded));
        let wrapped = cursor
            .into_iter()
            .flat_map(|id| self.entries.range::<AgentId, _>(..=id));
        let ordered: Vec<_> = following.chain(wrapped).collect();
        let observations: Vec<_> = ordered
            .iter()
            .map(|(id, entry)| (entry.pending, in_flight.contains(*id)))
            .collect();
        let spent: Vec<_> = scheduler_retry_reap_selection(&observations)
            .into_iter()
            .map(|index| {
                let (id, entry) = ordered[index];
                SpentRetry {
                    id: id.clone(),
                    revision: entry.retry.revision,
                }
            })
            .collect();
        self.reap_after = Some(now + REAP_INTERVAL);
        if let Some(last) = spent.last() {
            self.reap_cursor = Some(last.id.clone());
            self.reaping = true;
        }
        spent
    }

    // formal: no decision — Clear the running-task marker when its task returns
    pub fn reap_completed(&mut self) {
        self.reaping = false;
    }

    // formal: core — Match the exact still spent revision selected by the existing ordered map | scheduler_retry_rules::scheduler_retry_reap
    pub fn finish_reap(&mut self, superseded: Vec<SpentRetry>) {
        for spent in superseded {
            let retained = self
                .entries
                .get(&spent.id)
                .map(|entry| (entry.retry.revision, entry.pending));
            if scheduler_retry_reap(retained, spent.revision) {
                self.finish(&spent.id);
            }
        }
    }
}

//! Immutable output evidence shares the source cache and per-Agent load lock.
//! A cache hit supplies data only; callers still perform their own release fence.
use super::*;
use crate::observation_cache_admission_rules::{
    observation_fold_memo_key, observation_fold_memo_update, observation_memo_admission,
    observation_window_admission, ObservationFoldMemo, ObservationOutputAdmission,
};
use crate::observation_generation_rules::{
    first_generation_cohort, generation_cohort_join, observation_cohort_room,
    observation_generation_source, observation_opening_cohort, observation_output_lane,
    GenerationCohortJoin, ObservationGenerationSource, ObservationOutputLane,
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent};

type OutputGeneration = (Vec<u8>, uuid::Uuid);
type GenerationReply = oneshot::Sender<OutputGeneration>;

#[derive(Default)]
pub(super) struct GenerationWaiters(Vec<GenerationCohort>);

struct GenerationCohort {
    agent: Agent,
    replies: Vec<GenerationReply>,
}

impl GenerationWaiters {
    // formal: core — Prune closed replies, check the full surviving queue, and join the first exact Agent cohort. | observation_generation_rules::generation_cohort_join
    fn join(&mut self, agent: &Agent) -> oneshot::Receiver<OutputGeneration> {
        self.0.retain_mut(|cohort| {
            cohort.replies.retain(|reply| !reply.is_closed());
            !cohort.replies.is_empty()
        });
        let room = observation_cohort_room(
            self.0.len(),
            |index| self.0[index].replies.len(),
            MAX_OBSERVATION_COHORT,
        );
        let (reply, receive) = oneshot::channel();
        match generation_cohort_join(self.0.len(), room, |index| &self.0[index].agent == agent) {
            GenerationCohortJoin::Full => {}
            GenerationCohortJoin::Existing(index) => self.0[index].replies.push(reply),
            GenerationCohortJoin::New => self.0.push(GenerationCohort {
                agent: agent.clone(),
                replies: vec![reply],
            }),
        }
        receive
    }

    // formal: core — Take the first exact Agent cohort with the original swap removal. | observation_generation_rules::first_generation_cohort
    fn take(&mut self, agent: &Agent) -> Vec<GenerationReply> {
        first_generation_cohort(self.0.len(), |index| &self.0[index].agent == agent)
            .map(|index| self.0.swap_remove(index).replies)
            .unwrap_or_default()
    }
}

pub(super) struct OutputFlight<'a> {
    service: &'a AgentObservationService,
    authority: Arc<AgentObservationAuthority>,
    key: Vec<u8>,
    previous: Vec<u8>,
    _guard: tokio::sync::OwnedMutexGuard<()>,
}
impl AgentObservationService {
    // formal: core — Keep the checked lane, receiver result and opening cohort under the original flight. | observation_generation_rules::observation_output_lane | observation_generation_rules::observation_generation_source | observation_generation_rules::observation_opening_cohort
    pub(super) async fn output_flight(
        &self,
        agent: &Agent,
        turn: Option<u64>,
        opening: bool,
    ) -> Result<Option<OutputFlight<'_>>, SandboxStoreError> {
        let fallback = durable_read_fallback();
        if !matches!(
            observation_output_lane::<()>(fallback, None),
            ObservationOutputLane::Inspect,
        ) {
            return Ok(None);
        }
        let lane = self
            .registry
            .lock()
            .unwrap()
            .lanes
            .get(agent.id.as_str())
            .map(|lane| {
                (
                    lane.authority.clone(),
                    lane.flight.clone(),
                    lane.output_waiters.clone(),
                )
            });
        let ObservationOutputLane::Held((authority, flight, waiters)) =
            observation_output_lane(fallback, Some(lane))
        else {
            return Ok(None);
        };
        if !observation_reads_ready(authority.current(), || self.store.ready()) {
            return Err(SandboxStoreError::Unavailable("read custody ended".into()));
        }
        let mut reply = waiters.lock().unwrap().join(agent);
        let guard = flight.lock_owned().await;
        if !observation_reads_ready(authority.current(), || self.store.ready()) {
            return Err(SandboxStoreError::Unavailable("read custody ended".into()));
        }
        let (generation, cohort_id) = match observation_generation_source(reply.try_recv()) {
            ObservationGenerationSource::Retained(generation) => generation,
            ObservationGenerationSource::ReadStore => {
                // Only readers already waiting for this exact Agent may share
                // the snapshot. Later arrivals must check the store again.
                let cohort = waiters.lock().unwrap().take(agent);
                let Some(generation) = self.store.output_generation(agent).await? else {
                    return Ok(None);
                };
                let cohort_id = uuid::Uuid::new_v4();
                for reply in cohort {
                    let _ = reply.send((generation.clone(), cohort_id));
                }
                (generation, cohort_id)
            }
        };
        let key = serde_json::to_vec(&(
            2_u8,
            &agent.id,
            &agent.created_at,
            agent.revision,
            agent.conversation.runtime_generation,
            agent.conversation.last_seq,
            generation,
            turn,
            observation_opening_cohort(opening, cohort_id),
        ))
        .expect("output source coordinates serialize");
        let previous = serde_json::to_vec(&(4_u8, &agent.id, &agent.created_at, turn))
            .expect("output identity serializes");
        Ok(Some(OutputFlight {
            service: self,
            authority,
            key,
            previous,
            _guard: guard,
        }))
    }
}
impl OutputFlight<'_> {
    // formal: no decision — Append the original coordinate bytes to the existing flight key.
    fn key(&self, coordinate: &[u8]) -> Vec<u8> {
        let mut key = self.key.clone();
        key.extend_from_slice(coordinate);
        key
    }
}

impl ObservationOutput for OutputFlight<'_> {
    // formal: no decision — Clone the original flight key.
    fn identity(&self) -> Vec<u8> {
        self.key.clone()
    }
    // formal: no decision — Forward the original previous-window key to the cache and return its result.
    fn previous_window(&self) -> Option<Arc<layer2_core::sandbox::store::AgentResponseLogWindow>> {
        self.service.cache.lock().unwrap().get(&self.previous)
    }
    // formal: core — Encode the original window, then sample custody only within the cache bound. | observation_cache_admission_rules::observation_window_admission
    fn remember_window(&self, window: layer2_core::sandbox::store::AgentResponseLogWindow) {
        let Ok(bytes) = serde_json::to_vec(&window) else {
            return;
        };
        let weight = bytes.len();
        let checked = observation_window_admission(weight, MAX_PAGE_BYTES, None, None);
        let live =
            (checked == ObservationOutputAdmission::InspectLease).then(|| self.authority.current());
        let checked = observation_window_admission(weight, MAX_PAGE_BYTES, live, None);
        let ready = (checked == ObservationOutputAdmission::InspectStore)
            .then(|| self.service.store.ready());
        if observation_window_admission(weight, MAX_PAGE_BYTES, live, ready)
            == ObservationOutputAdmission::Insert
        {
            self.service.cache.lock().unwrap().insert(
                self.previous.clone(),
                Arc::new(window),
                weight,
            );
        }
    }
    // formal: no decision — Forward the flight and coordinate key to the same cache and return its result.
    fn lookup(&self, coordinate: &[u8]) -> Option<ObservationMemo> {
        self.service
            .cache
            .lock()
            .unwrap()
            .get_erased(&self.key(coordinate))
    }

    // formal: core — Sample custody before encoding once and insert only within the cache bound. | observation_cache_admission_rules::observation_memo_admission
    fn insert_encoded(&self, coordinate: &[u8], encode: ObservationMemoEncode<'_>) {
        let live = self.authority.current();
        let checked = observation_memo_admission(live, None, None, MAX_PAGE_BYTES);
        let ready = (checked == ObservationOutputAdmission::InspectStore)
            .then(|| self.service.store.ready());
        if observation_memo_admission(live, ready, None, MAX_PAGE_BYTES)
            != ObservationOutputAdmission::Encode
        {
            return;
        }
        let Some((value, bytes)) = encode(MAX_PAGE_BYTES) else {
            return;
        };
        if observation_memo_admission(live, ready, Some(bytes), MAX_PAGE_BYTES)
            == ObservationOutputAdmission::Insert
        {
            self.service
                .cache
                .lock()
                .unwrap()
                .insert(self.key(coordinate), value, bytes);
        }
    }
}

impl AgentObservationService {
    // formal: core — Use the exact type and fingerprint key and the one updater result under the original lock. | observation_cache_admission_rules::observation_fold_memo_key, observation_cache_admission_rules::observation_fold_memo_update
    pub(super) fn memoize_fold(
        &self,
        type_name: &'static str,
        fingerprint: [u8; 32],
        update: ObservationMemoUpdate<'_>,
    ) {
        let key = observation_fold_memo_key(type_name.as_bytes(), &fingerprint);
        // Keep both the typed hit and miss builder inside the original cache lock.
        let mut cache = self.cache.lock().unwrap();
        let cached = cache.get_erased(&key);
        let replacement = update(cached, MAX_PAGE_BYTES);
        if let ObservationFoldMemo::Record(value, bytes) = observation_fold_memo_update(replacement) {
            cache.insert(key, value, bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::sandbox::observer_read_test_support::{history, setup, Reply};

    #[tokio::test]
    async fn generation_waiters_count_live_replies_across_distinct_full_agents() {
        let (store, _, _, _) = setup(Reply::Missing).await;
        let agent = history(&store).await;
        let mut updated = agent.clone();
        updated.revision += 1;
        let mut waiters = GenerationWaiters::default();
        let mut first: Vec<_> = (0..60).map(|_| waiters.join(&agent)).collect();
        let mut second: Vec<_> = (0..40).map(|_| waiters.join(&updated)).collect();

        assert!(matches!(
            waiters.join(&agent).try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
        drop(first.pop());
        first.push(waiters.join(&agent));

        let updated_replies = waiters.take(&updated);
        assert_eq!(updated_replies.len(), second.len());
        for sender in updated_replies {
            sender.send((vec![9], uuid::Uuid::nil())).unwrap();
        }
        assert_eq!(second[0].try_recv().unwrap().0, vec![9]);
        assert!(matches!(first[0].try_recv(), Err(oneshot::error::TryRecvError::Empty)));
        assert_eq!(waiters.take(&agent).len(), first.len());
        assert!(waiters.take(&updated).is_empty());
    }
}

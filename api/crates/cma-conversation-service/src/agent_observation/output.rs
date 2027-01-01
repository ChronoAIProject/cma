//! Immutable output evidence shares the source cache and per-Agent load lock.
//! A cache hit supplies data only; callers still perform their own release fence.
use super::*;
use crate::observation_cache_admission_rules::{
    observation_memo_admission, observation_window_admission, ObservationOutputAdmission,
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
    fn join(&mut self, agent: &Agent) -> oneshot::Receiver<OutputGeneration> {
        let mut queued = 0;
        self.0.retain_mut(|cohort| {
            cohort.replies.retain(|reply| !reply.is_closed());
            queued += cohort.replies.len();
            !cohort.replies.is_empty()
        });
        let (reply, receive) = oneshot::channel();
        if queued < MAX_OBSERVATION_COHORT {
            if let Some(cohort) = self.0.iter_mut().find(|cohort| &cohort.agent == agent) {
                cohort.replies.push(reply);
            } else {
                self.0.push(GenerationCohort {
                    agent: agent.clone(),
                    replies: vec![reply],
                });
            }
        }
        receive
    }

    fn take(&mut self, agent: &Agent) -> Vec<GenerationReply> {
        self.0
            .iter()
            .position(|cohort| &cohort.agent == agent)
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
    pub(super) async fn output_flight(
        &self,
        agent: &Agent,
        turn: Option<u64>,
        opening: bool,
    ) -> Result<Option<OutputFlight<'_>>, SandboxStoreError> {
        if durable_read_fallback() {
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
        let Some((authority, flight, waiters)) = lane else {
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
        let (generation, cohort_id) = match reply.try_recv() {
            Ok(generation) => generation,
            Err(_) => {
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
            opening.then_some(cohort_id),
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
    fn key(&self, coordinate: &[u8]) -> Vec<u8> {
        let mut key = self.key.clone();
        key.extend_from_slice(coordinate);
        key
    }
}

impl ObservationOutput for OutputFlight<'_> {
    fn identity(&self) -> Vec<u8> {
        self.key.clone()
    }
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
    pub(super) fn memoize_fold(
        &self,
        type_name: &'static str,
        fingerprint: [u8; 32],
        update: ObservationMemoUpdate<'_>,
    ) {
        let mut key = vec![3];
        key.extend_from_slice(type_name.as_bytes());
        key.extend_from_slice(&fingerprint);
        // Keep both the typed hit and miss builder inside the original cache lock.
        let mut cache = self.cache.lock().unwrap();
        let cached = cache.get_erased(&key);
        if let Some((value, bytes)) = update(cached, MAX_PAGE_BYTES) {
            cache.insert(key, value, bytes);
        }
    }
}

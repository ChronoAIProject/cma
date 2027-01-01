//! Source-page loading under the Observer’s original flight and custody.

use super::*;
use crate::observation_cache_admission_rules::{
    observation_page_admission, observation_page_read, source_page_weight, ObservationPageRead,
    SourcePageAdmission,
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogEntry};

impl AgentObservationService {
    // formal: core — Read the exact cached page or load once, then count and admit its complete evidence. | observation_cache_admission_rules::observation_page_read | observation_cache_admission_rules::source_page_weight | observation_cache_admission_rules::observation_page_admission
    pub(super) async fn source_page<F, Fut>(
        &self,
        agent: &Agent,
        coordinates: (u64, u64, u16, bool),
        load: F,
    ) -> Result<ObservationSourcePage, SandboxStoreError>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<Option<Vec<AgentLogEntry>>, SandboxStoreError>>,
    {
        let lane = self
            .registry
            .lock()
            .unwrap()
            .lanes
            .get(agent.id.as_str())
            .map(|lane| (lane.authority.clone(), lane.flight.clone()));
        let Some((authority, flight)) = lane else {
            return Ok(ObservationSourcePage::new(
                load().await?.map(Arc::new),
                None,
            ));
        };
        let flight = flight.lock_owned().await;
        if !observation_reads_ready(self.store.ready(), || authority.current()) {
            return Err(SandboxStoreError::Unavailable("read custody ended".into()));
        }
        let generation = self.store.source_generation(agent).await?;
        let key = generation.map(|generation| {
            serde_json::to_vec(&(
                1_u8,
                &agent.id,
                &agent.created_at,
                agent.revision,
                agent.conversation.runtime_generation,
                agent.conversation.last_seq,
                generation,
                coordinates,
            ))
            .expect("source coordinates serialize")
        });
        let cache_key = key.as_deref();
        if let ObservationPageRead::Lookup(lookup) =
            observation_page_read::<Arc<Vec<AgentLogEntry>>>(cache_key, None)
        {
            let mut cache = self.cache.lock().unwrap();
            if let ObservationPageRead::Cached(page) =
                observation_page_read(cache_key, Some(cache.get(lookup)))
            {
                return Ok(ObservationSourcePage::new(Some(page), Some(flight)));
            }
        }
        let Some(page) = load().await? else {
            return Ok(ObservationSourcePage::new(None, Some(flight)));
        };
        let bytes = source_page_weight(
            &page,
            |entry| serde_json::to_vec(entry).map(|value| value.len()),
            |total, size| {
                // Preserve the original Rust addition's overflow behavior for this build.
                let _ = total + size;
            },
        )
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let page = Arc::new(page);
        if let Some(key) = key {
            let entries = page.len();
            let checked = observation_page_admission(bytes, MAX_PAGE_BYTES, entries, None, None);
            let live = (checked == SourcePageAdmission::InspectLease).then(|| authority.current());
            let checked = observation_page_admission(bytes, MAX_PAGE_BYTES, entries, live, None);
            let ready = (checked == SourcePageAdmission::InspectStore).then(|| self.store.ready());
            if observation_page_admission(bytes, MAX_PAGE_BYTES, entries, live, ready)
                == SourcePageAdmission::Insert
            {
                self.cache.lock().unwrap().insert(key, page.clone(), bytes);
            }
        }
        Ok(ObservationSourcePage::new(Some(page), Some(flight)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_byte_budget_evicts_the_oldest_verified_payload() {
        let page = Arc::new(vec![AgentLogEntry {
            agent_id: AgentId("fixture".into()),
            seq: 1,
            appended_at: "2026-11-16T00:00:00Z".into(),
            kind: layer2_core::sandbox::AgentLogKind::AgentMessage {
                content: "x".repeat(MAX_PAGE_BYTES - 1024),
            },
        }]);
        let bytes = serde_json::to_vec(&page[0]).unwrap().len();
        let mut cache = Cache::default();
        for key in 0..17 {
            cache.insert(vec![key], page.clone(), bytes);
        }
        assert!(cache.weight() <= MAX_CACHED_BYTES);
        assert!(cache.get::<Vec<AgentLogEntry>>(&[0]).is_none());
        assert_eq!(*cache.get::<Vec<AgentLogEntry>>(&[16]).unwrap(), *page);
    }
}

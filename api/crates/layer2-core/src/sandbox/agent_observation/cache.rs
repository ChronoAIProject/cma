//! Source-page loading under the Observer's original flight and custody.
use super::*;
use crate::sandbox::{store::SandboxStoreError, Agent, AgentLogEntry};

pub(in crate::sandbox) struct SourcePage {
    pub entries: Option<Arc<Vec<AgentLogEntry>>>,
    // Retain serialization while the caller consumes a reusable page.
    _flight: Option<tokio::sync::OwnedMutexGuard<()>>,
}

impl AgentObservationService {
    pub(in crate::sandbox) async fn source_page<F, Fut>(
        &self,
        agent: &Agent,
        coordinates: (u64, u64, u16, bool),
        load: F,
    ) -> Result<SourcePage, SandboxStoreError>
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
            return Ok(SourcePage {
                entries: load().await?.map(Arc::new),
                _flight: None,
            });
        };
        let flight = flight.lock_owned().await;
        if !self.store.ready() || !authority.current() {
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
        if let Some(key) = &key {
            if let Some(page) = self.cache.lock().unwrap().get(key) {
                return Ok(SourcePage {
                    entries: Some(page),
                    _flight: Some(flight),
                });
            }
        }
        let Some(page) = load().await? else {
            return Ok(SourcePage {
                entries: None,
                _flight: Some(flight),
            });
        };
        let bytes = page
            .iter()
            .try_fold(0, |total, entry| {
                serde_json::to_vec(entry).map(|value| total + value.len())
            })
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let page = Arc::new(page);
        if let Some(key) = key {
            if bytes <= MAX_PAGE_BYTES
                && page.len() <= 201
                && authority.current()
                && self.store.ready()
            {
                self.cache.lock().unwrap().insert(key, page.clone(), bytes);
            }
        }
        Ok(SourcePage {
            entries: Some(page),
            _flight: Some(flight),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cma_conversation_domain::observation_cache::Cache;

    #[test]
    fn cache_byte_budget_evicts_the_oldest_verified_payload() {
        let page = Arc::new(vec![AgentLogEntry {
            agent_id: AgentId("fixture".into()),
            seq: 1,
            appended_at: "2026-11-16T00:00:00Z".into(),
            kind: crate::sandbox::AgentLogKind::AgentMessage {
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

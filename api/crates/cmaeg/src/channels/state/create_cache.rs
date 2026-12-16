use std::{collections::BTreeMap, sync::Arc, time::Instant};
use tokio::sync::{Mutex, OwnedMutexGuard};

const CAPACITY: usize = 10_000;
type Slot = Arc<Mutex<Option<CachedResponse>>>;

#[derive(Debug, Clone)]
pub(crate) struct CachedResponse {
    pub expires_at: Instant,
    pub body: serde_json::Value,
    pub fingerprint: String,
}

#[derive(Default)]
pub(crate) struct CreateCache {
    entries: Mutex<BTreeMap<(String, String), Slot>>,
}

impl CreateCache {
    // Reserve a slot before the provider can allocate a channel. Only the
    // same creator and key wait for that allocation or reuse its response.
    pub(crate) async fn lock(
        &self,
        key: (String, String),
    ) -> Option<OwnedMutexGuard<Option<CachedResponse>>> {
        let slot = {
            let mut entries = self.entries.lock().await;
            let now = Instant::now();
            entries.retain(|_, slot| {
                // Active owners and queued callers hold a strong reference.
                Arc::get_mut(slot).is_none_or(|cell| {
                    cell.get_mut()
                        .as_ref()
                        .is_some_and(|entry| entry.expires_at > now)
                })
            });
            if entries.len() >= CAPACITY && !entries.contains_key(&key) {
                return None;
            }
            entries.entry(key).or_default().clone()
        };
        let mut entry = slot.lock_owned().await;
        if entry
            .as_ref()
            .is_some_and(|cached| cached.expires_at <= Instant::now())
        {
            *entry = None;
        }
        Some(entry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::Duration,
    };

    fn key(owner: &str, key: &str) -> (String, String) {
        (owner.into(), key.into())
    }

    fn response() -> CachedResponse {
        CachedResponse {
            expires_at: Instant::now() + Duration::from_secs(600),
            body: serde_json::json!({"channel_id":"fixture"}),
            fingerprint: "original".into(),
        }
    }

    #[tokio::test(start_paused = true)]
    async fn slow_creation_only_blocks_the_same_creator_and_key() {
        let cache = CreateCache::default();
        let original = key("owner", "one");
        let held = cache.lock(original.clone()).await.unwrap();
        let deadline = Duration::from_millis(100);
        let others = (1..100).map(|i| cache.lock(key(&format!("other-{i}"), "one")));
        let ready = tokio::time::timeout(deadline, futures_util::future::join_all(others))
            .await
            .unwrap();
        assert!(ready.into_iter().all(|slot| slot.unwrap().is_none()));
        assert!(cache.lock(key("owner", "two")).await.unwrap().is_none());
        assert!(tokio::time::timeout(deadline, cache.lock(original.clone()))
            .await
            .is_err());
        drop(held);
        let slot = cache.lock(original).await.unwrap();
        assert!(
            slot.is_none(),
            "a cancelled create cannot publish a response"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn concurrent_retries_share_one_success_and_retain_the_original_fingerprint() {
        let cache = CreateCache::default();
        let allocations = AtomicUsize::new(0);
        futures_util::future::join_all((0..100).map(|_| async {
            let mut slot = cache.lock(key("owner", "one")).await.unwrap();
            if slot.is_none() {
                allocations.fetch_add(1, Ordering::Relaxed);
                tokio::time::sleep(Duration::from_secs(1)).await;
                *slot = Some(response());
            }
            let cached = slot.as_ref().unwrap();
            assert_eq!(cached.fingerprint, "original");
            assert_eq!(cached.body["channel_id"], "fixture");
        }))
        .await;
        assert_eq!(allocations.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn full_cache_counts_active_keys_but_allows_replays_and_reclaims_expired_slots() {
        let cache = CreateCache::default();
        let pending = cache.lock(key("owner", "pending")).await.unwrap();
        {
            let mut entries = cache.entries.lock().await;
            for index in 1..CAPACITY {
                entries.insert(
                    key("owner", &index.to_string()),
                    Arc::new(Mutex::new(Some(response()))),
                );
            }
        }
        assert!(cache.lock(key("other", "new")).await.is_none());
        let mut replay = cache.lock(key("owner", "1")).await.unwrap();
        replay.as_mut().unwrap().expires_at = Instant::now();
        drop(replay);
        let new = cache.lock(key("other", "new")).await.unwrap();
        assert!(new.is_none());
        assert!(cache.lock(key("owner", "1")).await.is_none());
        drop(pending);
        assert!(cache.lock(key("owner", "1")).await.unwrap().is_none());
    }
}

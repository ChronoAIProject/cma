//! Byte-weighted storage of immutable, caller-verified Observation values.

use std::{any::Any, collections::VecDeque, sync::Arc};

pub mod rules;
use rules::{cache_key_position, cache_needs_eviction};
pub use rules::{MAX_CACHED_BYTES, MAX_PAGE_BYTES};

/// Immutable values held under the caller's cache lock.
#[derive(Default)]
pub struct Cache {
    pages: VecDeque<(Vec<u8>, Arc<dyn Any + Send + Sync>, usize)>,
    bytes: usize,
}

impl Cache {
    /// The accounted byte weight of the currently retained values.
    // formal: no decision — Return the current stored weight.
    pub fn weight(&self) -> usize {
        self.bytes
    }

    // formal: core — Look up the exact byte key in queue order. | observation_cache::rules::cache_key_position
    fn position(&self, key: &[u8]) -> Option<usize> {
        let (front, back) = self.pages.as_slices();
        cache_key_position(front, back, key)
    }

    /// A hit refreshes recency before the caller checks the payload type.
    // formal: blocked — Promote the exact cache hit and clone its immutable payload. | VecDeque and Arc | The position rule chooses the exact hit. | observation_cache::lookup_refreshes_recency_even_with_the_wrong_type
    pub fn get_erased(&mut self, key: &[u8]) -> Option<Arc<dyn Any + Send + Sync>> {
        let index = self.position(key)?;
        let entry = self.pages.remove(index)?;
        let value = entry.1.clone();
        self.pages.push_back(entry);
        Some(value)
    }

    /// Read a cached value of the requested type.
    // formal: blocked — Keep the original downcast after cache lookup and recency refresh. | Any and Arc | The position rule chooses the exact hit. | observation_cache::lookup_refreshes_recency_even_with_the_wrong_type
    pub fn get<T: Any + Send + Sync>(&mut self, key: &[u8]) -> Option<Arc<T>> {
        self.get_erased(key)?.downcast().ok()
    }

    /// Replace the exact key, then remove oldest entries until this value fits.
    // formal: blocked — Apply the checked key selection and eviction limit to the queue and subtract the actual weights of removed entries. | VecDeque and Arc | The queue supplies the original oldest entry and its weight. | observation_cache::eviction_respects_count_weight_and_replacement
    pub fn insert(&mut self, key: Vec<u8>, page: Arc<dyn Any + Send + Sync>, bytes: usize) {
        if let Some(index) = self.position(&key) {
            if let Some((_, _, size)) = self.pages.remove(index) {
                self.bytes -= size;
            }
        }
        while cache_needs_eviction(self.bytes, bytes, self.pages.len()) {
            let Some((_, _, size)) = self.pages.pop_front() else {
                break;
            };
            self.bytes -= size;
        }
        self.bytes += bytes;
        self.pages.push_back((key, page, bytes));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replacing_verified_data_reclaims_the_previous_weight_and_keeps_the_latest_value() {
        let mut cache = Cache::default();
        cache.insert(vec![1], Arc::new(vec![7u64]), 128);
        cache.insert(vec![1], Arc::new(vec![9u64]), 256);
        assert_eq!(cache.bytes, 256);
        assert_eq!(cache.pages.len(), 1);
        assert_eq!(*cache.get::<Vec<u64>>(&[1]).unwrap(), vec![9]);
        assert!(cache.get::<Vec<String>>(&[1]).is_none());
    }
}

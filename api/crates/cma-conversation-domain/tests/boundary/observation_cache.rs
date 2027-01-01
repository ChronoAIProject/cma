use std::sync::Arc;

use cma_conversation_domain::observation_cache::{
    rules::{cache_key_position, cache_keys_equal, cache_needs_eviction},
    Cache,
};

#[test]
fn keys_compare_every_byte_and_the_length() {
    assert!(cache_keys_equal(&[0, 255], &[0, 255]));
    assert!(!cache_keys_equal(&[0], &[0, 255]));
    assert!(!cache_keys_equal(&[0, 254], &[0, 255]));
    let front = [(vec![6], 1, 10), (vec![7], 2, 20)];
    let back = [(vec![7], 3, 30), (vec![8], 4, 40)];
    assert_eq!(cache_key_position(&front, &back, &[7]), Some(1));
    assert_eq!(cache_key_position(&front, &back, &[8]), Some(3));
    assert_eq!(cache_key_position(&front, &back, &[9]), None);
}

#[test]
fn eviction_respects_count_weight_and_replacement() {
    assert!(!cache_needs_eviction(67_108_863, 1, 255));
    assert!(cache_needs_eviction(67_108_863, 2, 255));
    assert!(cache_needs_eviction(0, 1, 256));
    assert!(cache_needs_eviction(usize::MAX, 1, 1));

    let mut cache = Cache::default();
    cache.insert(vec![1], Arc::new(7u32), 40_000_000);
    cache.insert(vec![2], Arc::new(8u32), 25_000_000);
    cache.insert(vec![1], Arc::new(9u32), 30_000_000);
    assert_eq!(cache.weight(), 55_000_000);
    assert_eq!(cache.get::<u32>(&[2]).as_deref(), Some(&8));
    cache.insert(vec![3], Arc::new(10u32), 15_000_000);
    assert_eq!(cache.weight(), 40_000_000);
    assert!(cache.get::<u32>(&[1]).is_none());
    assert_eq!(cache.get::<u32>(&[2]).as_deref(), Some(&8));
    assert_eq!(cache.get::<u32>(&[3]).as_deref(), Some(&10));
}

#[test]
fn lookup_refreshes_recency_even_with_the_wrong_type() {
    let mut cache = Cache::default();
    for key in 0u8..=255 {
        cache.insert(vec![key], Arc::new(key), 1);
    }
    assert!(cache.get::<u32>(&[0]).is_none());
    cache.insert(vec![0, 1], Arc::new(256u32), 1);
    assert_eq!(cache.weight(), 256);
    assert!(cache.get_erased(&[1]).is_none());
    assert_eq!(cache.get::<u8>(&[0]).as_deref(), Some(&0));
    let value = cache
        .get_erased(&[0, 1])
        .unwrap()
        .downcast::<u32>()
        .unwrap();
    assert_eq!(*value, 256);
}

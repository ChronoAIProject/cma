use cma_core_store::agent_connection_observations::rules::*;

#[test]
fn only_a_small_named_row_is_kept() {
    assert_eq!(cache_use(Some(0), 0), CacheUse::Keep);
    assert_eq!(cache_use(Some(512), 256 * 1024), CacheUse::Keep);
    assert_eq!(cache_use(Some(512), 256 * 1024 + 1), CacheUse::Replace);
    assert_eq!(cache_use(Some(513), 1), CacheUse::Bypass);
    assert_eq!(cache_use(None, 1), CacheUse::Bypass);
}

#[test]
fn only_the_same_live_row_is_reused() {
    let reuse =
        |kept, row: &'static [u8]| observation_reusable(kept, row, |left, right| left == right);
    assert!(reuse(Some((1, b"row")), b"row"));
    assert!(!reuse(Some((0, b"row")), b"row"));
    assert!(!reuse(Some((1, b"old")), b"row"));
    assert!(!reuse(None, b"row"));
    assert!(entry_live(1) && !entry_live(0));
}

#[test]
fn a_full_cache_admits_nothing() {
    let size = EntrySize {
        row: 100,
        id: 10,
        agent: 10,
        sandbox: 20,
        conversation: 30,
    };
    assert_eq!(admitted_charge(0, 0, &size), Some(170));
    assert_eq!(admitted_charge(1023, MAX_BYTES - 170, &size), Some(170));
    assert_eq!(admitted_charge(1023, MAX_BYTES - 169, &size), None);
    assert_eq!(admitted_charge(1024, 0, &size), None);
    let huge = EntrySize {
        row: usize::MAX,
        ..size
    };
    assert_eq!(admitted_charge(0, 0, &huge), None);
}

#[test]
fn only_a_completed_pass_keeps_the_cache() {
    assert!(pass_clears(false) && !pass_clears(true));
}

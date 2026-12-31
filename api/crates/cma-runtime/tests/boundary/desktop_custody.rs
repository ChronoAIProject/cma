use cma_runtime::desktop_custody::*;

#[test]
fn desktop_revision_contract() {
    assert_eq!(desktop_next_revision(7), Some(8));
    assert_eq!(desktop_next_revision(u64::MAX - 1), Some(u64::MAX));
    assert_eq!(desktop_next_revision(u64::MAX), None);
}

#[test]
fn desktop_retire_contract() {
    assert_eq!(desktop_retire_floor(Some(7u64)), Some((7, true)));
    assert_eq!(desktop_retire_floor::<u64>(None), None);
}

#[test]
fn desktop_observe_contract() {
    assert!(desktop_observe_custody(false));
    assert!(!desktop_observe_custody(true));
}

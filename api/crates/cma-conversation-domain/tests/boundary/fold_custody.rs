use cma_conversation_domain::fold_custody::{
    accepts_admitted_assembly, legacy_fold_has_room, MAX_LEGACY_LOG_ROWS,
};

#[test]
fn an_unsegmented_log_is_bounded() {
    assert_eq!(MAX_LEGACY_LOG_ROWS, 10_128);
    assert!(legacy_fold_has_room(0));
    assert!(legacy_fold_has_room(MAX_LEGACY_LOG_ROWS - 1));
    assert!(!legacy_fold_has_room(MAX_LEGACY_LOG_ROWS));
    assert!(!legacy_fold_has_room(u64::MAX));
}

#[test]
fn a_session_keeps_its_policy() {
    assert!(accepts_admitted_assembly(None));
    assert!(accepts_admitted_assembly(Some(true)));
    assert!(!accepts_admitted_assembly(Some(false)));
}

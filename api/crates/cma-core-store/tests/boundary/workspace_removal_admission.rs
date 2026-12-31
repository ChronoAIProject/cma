use cma_core_store::workspace_removal_admission::rules::{
    removal_admitted, removal_predecessor, RemovalPredecessor,
};

#[test]
fn removal_uses_the_existing_lease_and_exact_written_fence() {
    assert_eq!(
        removal_predecessor(false, false),
        RemovalPredecessor::Missing
    );
    assert_eq!(
        removal_predecessor(false, true),
        RemovalPredecessor::Discarded
    );
    assert_eq!(
        removal_predecessor(true, false),
        RemovalPredecessor::Current
    );
    assert_eq!(removal_predecessor(true, true), RemovalPredecessor::Current);
    assert!(!removal_admitted(8, None));
    assert!(!removal_admitted(8, Some(7)));
    assert!(!removal_admitted(8, Some(9)));
    assert!(removal_admitted(8, Some(8)));
    assert!(removal_admitted(u64::MAX, Some(u64::MAX)));
}

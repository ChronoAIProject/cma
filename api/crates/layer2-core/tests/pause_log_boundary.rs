use layer2_core::sandbox::store::pause_logs::{pause_log_successor, pause_log_tail};

#[test]
fn pause_log_tail_distinguishes_empty_mismatch_and_exact_tail() {
    assert_eq!(pause_log_tail(None, 0), Some(0));
    assert_eq!(pause_log_tail(None, 1), None);
    assert_eq!(pause_log_tail(Some(7), 7), Some(7));
    assert_eq!(pause_log_tail(Some(7), 6), None);
    assert_eq!(pause_log_tail(Some(7), 8), None);
    assert_eq!(pause_log_tail(Some(u64::MAX), u64::MAX), Some(u64::MAX));
    assert_eq!(pause_log_successor(0), Some(1));
    assert_eq!(pause_log_successor(u64::MAX - 1), Some(u64::MAX));
    assert_eq!(pause_log_successor(u64::MAX), None);
}

#[test]
fn lifecycle_agent_write_requires_the_exact_next_revision() {
    use layer2_core::sandbox::store::lifecycle_write::{
        lifecycle_agent_revision, LifecycleWriteRefusal,
    };

    assert_eq!(lifecycle_agent_revision(Some(7), 7, 8), Ok(()));
    assert_eq!(
        lifecycle_agent_revision(Some(8), 7, 8),
        Err(LifecycleWriteRefusal::Conflict)
    );
    assert_eq!(
        lifecycle_agent_revision(Some(7), 7, 7),
        Err(LifecycleWriteRefusal::Conflict)
    );
    assert_eq!(
        lifecycle_agent_revision(Some(7), 7, 9),
        Err(LifecycleWriteRefusal::Conflict)
    );
    assert_eq!(
        lifecycle_agent_revision(Some(u64::MAX - 1), u64::MAX - 1, u64::MAX),
        Ok(())
    );
    assert_eq!(
        lifecycle_agent_revision(Some(u64::MAX), u64::MAX, 0),
        Err(LifecycleWriteRefusal::Conflict)
    );
    assert_eq!(
        lifecycle_agent_revision(None, u64::MAX, 0),
        Err(LifecycleWriteRefusal::Missing)
    );
}

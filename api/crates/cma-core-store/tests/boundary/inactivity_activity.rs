use cma_core_store::sandbox_storage::inactivity_activity::rules::{
    activity_capture_agent, scoped_activity, ChangedAgent,
};

#[test]
fn capture_selects_only_the_original_live_agent() {
    assert_eq!(activity_capture_agent(true, 77), Some(77));
    assert_eq!(activity_capture_agent(false, 72), None);
}

#[test]
fn only_the_original_agent_can_reuse_an_empty_captured_head() {
    let record = ("agent-a", 1);
    let empty = (record, None::<u64>);
    let retained = (record, Some(34));
    let changed = ("agent-a", 2);
    let foreign = ("agent-b", 1);
    let equal = |left: &(&str, u64), right: &(&str, u64)| left == right;
    assert_eq!(
        scoped_activity(Some(&empty), &record, equal),
        Ok(Some(&None))
    );
    assert_eq!(
        scoped_activity(Some(&retained), &record, equal),
        Ok(Some(&Some(34)))
    );
    assert_eq!(
        scoped_activity::<_, Option<u64>, _>(None, &record, equal),
        Ok(None)
    );
    assert_eq!(
        scoped_activity(Some(&empty), &changed, equal),
        Err(ChangedAgent)
    );
    assert_eq!(
        scoped_activity(Some(&empty), &foreign, equal),
        Err(ChangedAgent)
    );
}

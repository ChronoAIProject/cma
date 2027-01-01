use cma_conversation_service::live_budget_stop_policy::{
    budget_stop_current_input, budget_stop_observation, budget_stop_retained, budget_stop_scope,
    BudgetStopObservation, BudgetStopStamp,
};

#[test]
fn requires_the_exact_agent_and_runtime_generation() {
    let stop = BudgetStopStamp { agent: "agent-a", generation: 3, turn: 5, reason: 2 };
    assert!(budget_stop_scope("agent-a", 3, stop));
    assert!(!budget_stop_scope("agent-a", 4, stop));
    assert!(!budget_stop_scope("agent-b", 3, stop));
}

#[test]
fn reread_requires_all_four_original_stop_fields() {
    let original = BudgetStopStamp { agent: "agent-a", generation: 3, turn: 5, reason: 2 };
    assert!(budget_stop_retained(original, Some(original)));
    assert!(!budget_stop_retained(original, None));
    for changed in [
        BudgetStopStamp { agent: "agent-b", ..original },
        BudgetStopStamp { generation: 4, ..original },
        BudgetStopStamp { turn: 6, ..original },
        BudgetStopStamp { reason: 3, ..original },
    ] {
        assert!(!budget_stop_retained(original, Some(changed)));
    }
}

#[test]
fn keeps_observed_absent_and_unavailable_separate() {
    assert_eq!(budget_stop_observation::<_, &str>(Ok(Some(27))), BudgetStopObservation::Observed(27));
    assert_eq!(budget_stop_observation::<u64, &str>(Ok(None)), BudgetStopObservation::Retry);
    assert_eq!(budget_stop_observation::<u64, _>(Err("unavailable")), BudgetStopObservation::Unavailable);
}

#[test]
fn reads_the_sender_only_for_the_current_stop() {
    let stop = BudgetStopStamp { agent: "agent-a", generation: 3, turn: 5, reason: 2 };
    let stale = budget_stop_current_input::<u64>("agent-a", 4, stop, || panic!("stale stop"));
    let foreign = budget_stop_current_input::<u64>("agent-b", 3, stop, || panic!("foreign stop"));
    assert_eq!(stale, None);
    assert_eq!(foreign, None);
    assert_eq!(budget_stop_current_input("agent-a", 3, stop, || Some(19)), Some(19));
    assert_eq!(budget_stop_current_input::<u64>("agent-a", 3, stop, || None), None);
}

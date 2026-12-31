use cma_trigger::agent_admission_protocol_rules::selected_trigger_launch;

#[test]
fn trigger_admission_protocol_requires_a_retained_aggregate_for_any_evidence() {
    assert_eq!(
        selected_trigger_launch(None::<u64>, false, true, "conflict"),
        Err("conflict")
    );
    assert_eq!(
        selected_trigger_launch(None::<u64>, true, false, "conflict"),
        Err("conflict")
    );
    assert_eq!(
        selected_trigger_launch(None::<u64>, true, true, "conflict"),
        Err("conflict")
    );
    assert_eq!(
        selected_trigger_launch(None::<u64>, false, false, "conflict"),
        Ok(None)
    );
    for (input, binding) in [(false, false), (true, true), (true, false), (false, true)] {
        assert_eq!(
            selected_trigger_launch(Some(41), input, binding, "conflict"),
            Ok(Some(41))
        );
    }
}

use cma_trigger::agent_admission_protocol_rules::selected_trigger_launch;
use vstd::prelude::*;

verus! {

pub fn check_selected_trigger_launch(receipt: bool, binding: bool, launch: u64) {
    let orphaned = selected_trigger_launch::<u64, u8>(None, false, true, 7);
    assert(orphaned == Err(7u8)); // checks selected_trigger_launch_result with check_selected_trigger_launch in trigger_admission_protocol_requires_a_retained_aggregate_for_any_evidence
    let input_only = selected_trigger_launch::<u64, u8>(None, true, false, 7);
    assert(input_only == Err(7u8));
    let absent = selected_trigger_launch::<u64, u8>(None, false, false, 7);
    assert(absent == Ok(None));
    let retained = selected_trigger_launch(Some(launch), receipt, binding, 7u8);
    assert(retained == Ok(Some(launch)));
}
}

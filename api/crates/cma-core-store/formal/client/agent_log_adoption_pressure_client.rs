use cma_core_store::agent_log_segments::adoption_pressure::rules::{
    bytes_below_trigger, measures_current_history, reaches_entry_trigger, MeasuredHistory,
};
use vstd::prelude::*;

verus! {
    pub fn check_adoption_entry_trigger(retained: u64, pending: u64) {
        let stage = reaches_entry_trigger(retained, pending, 7_500);
        assert(stage ==> retained as int + pending as int >= 7_500);
        let under = reaches_entry_trigger(7_498, 1, 7_500);
        let exact = reaches_entry_trigger(7_499, 1, 7_500);
        let overflow = reaches_entry_trigger(u64::MAX, 1, 7_500);
        assert(!under && exact && overflow); // checks adoption_entry_trigger with agent_log_adoption_pressure_client::check_adoption_entry_trigger in agent_log_adoption_pressure::adoption_starts_at_the_inclusive_entry_trigger
    }

    pub fn check_measured_history() {
        let measured = MeasuredHistory { revision: 4, head: 9, entries: 9 };
        let current = measures_current_history(measured, 4, 9);
        let revised = measures_current_history(measured, 5, 9);
        let appended = measures_current_history(measured, 4, 10);
        let gap = measures_current_history(MeasuredHistory { entries: 8, ..measured }, 4, 9);
        assert(current && !revised && !appended && !gap); // checks measured_history_rule with agent_log_adoption_pressure_client::check_measured_history in agent_log_adoption_pressure::a_stored_size_needs_the_exact_revision_and_history
    }

    pub fn check_measured_bytes(total: usize, added: usize) {
        let any = bytes_below_trigger(total, added, 100);
        assert(any is Some ==> total + added < 100);
        let under = bytes_below_trigger(60, 39, 100);
        let exact = bytes_below_trigger(60, 40, 100);
        let wide = bytes_below_trigger(usize::MAX, usize::MAX, 100);
        assert(under == Some(99usize) && exact is None && wide is None); // checks measured_bytes_rule with agent_log_adoption_pressure_client::check_measured_bytes in agent_log_adoption_pressure::encoded_rows_stage_at_the_inclusive_byte_trigger
    }
}

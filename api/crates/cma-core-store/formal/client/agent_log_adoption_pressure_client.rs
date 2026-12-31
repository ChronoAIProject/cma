use cma_core_store::agent_log_segments::adoption_pressure::rules::reaches_entry_trigger;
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
}

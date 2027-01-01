use cma_core_store::agent_log_segments::startup_failure_rules::*;
use vstd::prelude::*;

verus! {
    fn custody() {
        let asked = failure_custody(true, None);
        let held = failure_custody(true, Some(true));
        let lost = failure_custody(true, Some(false));
        let another = failure_custody(false, Some(true));
        let unasked = failure_custody(false, None);
        assert(asked is PinParents && held is Held && lost is Superseded && another is Superseded && unasked is Superseded); // checks startup_failure_custody_rule with startup_failure_custody_client::custody in startup_failure_custody::a_failed_startup_pins_only_the_parents_of_its_claimed_agent
    }
}

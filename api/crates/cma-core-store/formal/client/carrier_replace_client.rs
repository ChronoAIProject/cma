use cma_core_store::agent_capacity_recovery::carrier_replace::{
    recovery_carrier_can_replace, recovery_carrier_replaces, CarrierPosition,
};
use vstd::prelude::*;

verus! {
    fn replacement_advances_work_and_agent() {
        let retained = CarrierPosition { work_revision: 2, agent_revision: 11, through_sequence: 40 };
        let next = CarrierPosition { work_revision: 3, agent_revision: 12, through_sequence: 40 };
        let same_sequence = recovery_carrier_can_replace(retained, next);
        assert(same_sequence);
        let missing_step = CarrierPosition { work_revision: 4, ..next };
        let jumped = recovery_carrier_can_replace(retained, missing_step);
        assert(!jumped);
        let lower_sequence = CarrierPosition { through_sequence: 39, ..next };
        let backwards = recovery_carrier_can_replace(retained, lower_sequence);
        assert(!backwards);
        let old_agent = CarrierPosition { agent_revision: 11, ..next };
        let stale = recovery_carrier_can_replace(retained, old_agent);
        assert(!stale); // checks recovery_carrier_replacement_rule with carrier_replace_client::replacement_advances_work_and_agent in recovery_carrier_replace::replace_needs_the_exact_successor_and_new_agent_revision
    }

    fn replacement_keeps_request_and_target() {
        let retained = CarrierPosition { work_revision: 2, agent_revision: 11, through_sequence: 40 };
        let next = CarrierPosition { work_revision: 3, agent_revision: 12, through_sequence: 41 };
        let accepted = recovery_carrier_replaces(true, true, retained, next);
        assert(accepted);
        let backwards = recovery_carrier_replaces(true, true, next, retained);
        assert(!backwards);
        let other_request = recovery_carrier_replaces(false, true, retained, next);
        assert(!other_request);
        let other_target = recovery_carrier_replaces(true, false, retained, next);
        assert(!other_target); // checks recovery_carrier_successor_rule with carrier_replace_client::replacement_keeps_request_and_target in recovery_carrier_replace::a_replacement_needs_the_same_request_and_target
    }
}

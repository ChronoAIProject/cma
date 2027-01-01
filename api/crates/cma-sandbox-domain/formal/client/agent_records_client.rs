use cma_sandbox_domain::capabilities::*;
use vstd::prelude::*;

verus! {
pub fn check_offered(offered: &[RuntimeCapability])
    requires offered@ == seq![RuntimeCapability::Conversation, RuntimeCapability::Usage],
{
    let usage = is_offered(offered, RuntimeCapability::Usage);
    let steer = is_offered(offered, RuntimeCapability::Steer);
    proof { assert(offered@[1] == RuntimeCapability::Usage); }
    assert(usage && !steer); // checks offered_ability_rule with agent_records_client::check_offered in agent_records::a_request_names_its_first_missing_ability
}

pub fn check_missing(offered: &[RuntimeCapability], required: &[RuntimeCapability], fitting: &[RuntimeCapability])
    requires
        offered@ == seq![RuntimeCapability::Conversation, RuntimeCapability::Usage],
        required@ == seq![RuntimeCapability::Usage, RuntimeCapability::Steer, RuntimeCapability::Snapshot],
        fitting@ == seq![RuntimeCapability::Usage],
{
    let missing = first_missing(offered, required);
    let none = first_missing(offered, fitting);
    proof {
        assert(offered@[1] == RuntimeCapability::Usage && offered@.contains(required@[0]) && offered@.contains(fitting@[0]));
        assert(!offered@.contains(required@[1]));
    }
    let ghost exact = missing == Some(RuntimeCapability::Steer) && none is None;
    assert(exact); // checks missing_ability_rule with agent_records_client::check_missing in agent_records::a_request_names_its_first_missing_ability
}

} // verus!

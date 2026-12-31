use cma_core_store::trigger_first_messages::rules::*;
use vstd::prelude::*;

verus! {

fn one_binding_on_either_side_is_enough() {
    let neither = is_unbound(false, false);
    let stored = is_unbound(true, false);
    let named = is_unbound(false, true);
    assert(neither && !stored && !named); // checks first_binding_absent_rule with trigger_first_messages_client::one_binding_on_either_side_is_enough in trigger_first_messages::only_an_agent_without_any_binding_is_from_before
}

fn a_launch_loses_no_named_binding() {
    let own = launch_command(Some(BoundCommand { of_owner: true, has_response: true }), true);
    let foreign = launch_command(Some(BoundCommand { of_owner: false, has_response: true }), true);
    let silent = launch_command(Some(BoundCommand { of_owner: true, has_response: false }), false);
    let missing = launch_command(None, true);
    let before = launch_command(None, false);
    assert(own is Ok && foreign == Err::<(), LaunchRefusal>(LaunchRefusal::Owner) && silent == Err::<(), LaunchRefusal>(LaunchRefusal::Response) && missing == Err::<(), LaunchRefusal>(LaunchRefusal::Missing) && before is Ok); // checks first_binding_launch_rule with trigger_first_messages_client::a_launch_loses_no_named_binding in trigger_first_messages::a_launch_has_a_command_only_from_its_own_binding
}

fn a_missing_policy_is_revision_zero(kept: u64) {
    let missing = policy_revision(None);
    let stored = policy_revision(Some(kept));
    assert(missing == 0 && stored == kept); // checks first_binding_policy_rule with trigger_first_messages_client::a_missing_policy_is_revision_zero in trigger_first_message_execution::a_sandbox_without_a_policy_belongs_to_its_person
}

} // verus!

use cma_core_store::command_control_resources::rules::{
    command_row, lookups, required_row, Lookup, Resource,
};
use vstd::prelude::*;

verus! {
    pub fn command_lookup_order(target: u64, possible: Option<u64>) {
        let selected = lookups(Some(target));
        let resource_only = lookups::<u64>(None);
        assert((selected matches Lookup::Targeted { target: retained, aliases } && retained == target && aliases@[0]@ == "control"@ && aliases@[1]@ == "response"@) && resource_only is Resources); // checks control_snapshot_lookups with command_control_resources_client::command_lookup_order in command_control_resources::targeted_reads_control_before_response_and_policy
        let arbitrary = lookups(possible);
        assert(arbitrary is Resources <==> possible.is_none());
    }

    pub fn required_resource_precedence(row: u64) {
        let missing = required_row::<u64>(Resource::Agent, None);
        let empty_agent = required_row(Resource::Agent, Some((true, 17u64)));
        let empty_parent = required_row(Resource::Parent, Some((true, 17u64)));
        assert(missing == None && empty_agent == Some(17u64) && empty_parent == None); // checks control_required_row with command_control_resources_client::required_resource_precedence in command_control_resources::agent_decode_precedes_parent_and_empty_parent_is_missing
        let parent = required_row(Resource::Parent, Some((false, row)));
        assert(parent == Some(row));
    }

    pub fn targeted_rows_distinguish_eof_from_the_empty_sentinel(row: u64) {
        let exhausted = command_row::<u64>(None);
        let missing = command_row(Some((true, 27u64)));
        let existing = command_row(Some((false, row)));
        assert(exhausted is Err && missing == Ok(None) && existing == Ok(Some(row))); // checks control_command_row with command_control_resources_client::targeted_rows_distinguish_eof_from_the_empty_sentinel in command_control_resources::targeted_reads_control_before_response_and_policy
    }
}

use cma_core_store::agent_commands::queued_resource_fences::rules::{
    fence_plan, matched_resource, Resource, SchemaVersion,
};
use vstd::prelude::*;

verus! {
    pub fn agent_edit_precedes_sandbox_fence(agent: Resource<'_>, parent: Resource<'_>, edit: Option<u64>) {
        let steps = fence_plan(agent, parent, edit, 1);
        let first = &steps[0];
        let last = &steps[1];
        assert(first.row is Agent && first.resource == agent && first.prepared_update == edit && (first.schema matches SchemaVersion::Either(versions) && versions@[0] == 1 && versions@[1] == 2) && last.row is Sandbox && last.resource == parent && last.prepared_update.is_none() && (last.schema matches SchemaVersion::Exact(version) && version == 1)); // checks queued_resource_fence_order with queued_resource_fences_client::agent_edit_precedes_sandbox_fence in queued_resource_fences::edit_belongs_only_to_the_agent_and_parent_keeps_its_version
    }

    pub fn only_one_matched_resource_allows_the_next_effect(count: u64) {
        let absent = matched_resource(0);
        let exact = matched_resource(1);
        let duplicate = matched_resource(2);
        assert(!absent && exact && !duplicate); // checks queued_resource_fence_matches with queued_resource_fences_client::only_one_matched_resource_allows_the_next_effect in queued_resource_fences::only_one_guarded_match_can_advance
        let next = matched_resource(count);
        assert(next == (count == 1));
    }
}

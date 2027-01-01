use cma_core_store::agent_log_segments::reads::metadata::point::rules::{
    metadata_point, point_options, MetadataPoint,
};
use vstd::prelude::*;

verus! {

fn metadata_point_preserves_the_budget_and_original_options() {
    let budgeted = metadata_point(Some(7u64), Some(1u64), Some(2u64), true);
    let standard = metadata_point(None::<u64>, None::<u64>, None, true);
    let projection = metadata_point(None::<u64>, Some(1u64), None, false);
    let sort = metadata_point(None::<u64>, None, Some(2u64), true);
    assert((budgeted matches MetadataPoint::Budgeted { budget: 7, sort: Some(2) }) // checks metadata_point_read_rule with metadata_point_preserves_the_budget_and_original_options in agent_log_metadata_point::metadata_point_keeps_sort_projection_budget_and_snapshot
        && (standard matches MetadataPoint::Standard { snapshot: true })
        && (projection matches MetadataPoint::WithOptions { projection: Some(1), sort: None, snapshot: false })
        && (sort matches MetadataPoint::WithOptions { projection: None, sort: Some(2), snapshot: true }));
}

fn point_options_keep_both_values_and_the_snapshot_level() {
    let snapshot = point_options(Some(1u64), None, true);
    let current = point_options(None, Some(2u64), false);
    let ghost level = snapshot.concern matches Some(level) && level@ == "snapshot"@;
    assert(level && current.concern is None && (snapshot.projection, snapshot.sort) == (Some(1u64), None::<u64>) && (current.projection, current.sort) == (None::<u64>, Some(2u64))); // checks metadata_point_options_rule with point_options_keep_both_values_and_the_snapshot_level in agent_log_metadata_point::point_options_ask_for_a_snapshot_only_with_one
}

}

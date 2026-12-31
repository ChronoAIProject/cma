use cma_core_store::agent_log_segments::reads::metadata::point::rules::{
    metadata_point, MetadataPoint,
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

}

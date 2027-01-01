use cma_core_store::agent_log_segments::projection::point::rules::{
    filter_fields, read_path, PointLookup, ReadPath,
};
use vstd::prelude::*;

verus! {

fn point_read_uses_the_supplied_budget_or_the_original_snapshot() {
    let budget = read_path(Some(7u32), true);
    let snapshot = read_path(None::<u32>, true);
    let transaction = read_path(None::<u32>, false);
    assert((budget matches ReadPath::Budgeted { budget: 7 }) // checks projection_read_path_rule with point_read_uses_the_supplied_budget_or_the_original_snapshot in agent_log_projection_point::point_reads_keep_the_original_filter_and_budget_or_snapshot
        && (snapshot matches ReadPath::Point { snapshot: true })
        && (transaction matches ReadPath::Point { snapshot: false }));
}

fn point_filters_keep_the_original_lookup_identity_and_order() {
    let projection = filter_fields(PointLookup::Projection { agent: "agent" });
    let evidence = filter_fields(PointLookup::Evidence {
        agent: "agent", incarnation: "inc", generation: "generation", kind: "turn", key: "7",
    });
    assert(projection@.len() == 1 && evidence@.len() == 5 // checks projection_point_key_rule with point_filters_keep_the_original_lookup_identity_and_order in agent_log_projection_point::point_reads_keep_the_original_filter_and_budget_or_snapshot
        && (projection@[0].field@, projection@[0].value@) == ("_id"@, "agent"@)
        && (evidence@[0].field@, evidence@[0].value@) == ("agent_id"@, "agent"@)
        && (evidence@[1].field@, evidence@[1].value@) == ("incarnation"@, "inc"@)
        && (evidence@[2].field@, evidence@[2].value@) == ("evidence_generation"@, "generation"@)
        && (evidence@[3].field@, evidence@[3].value@) == ("kind"@, "turn"@)
        && (evidence@[4].field@, evidence@[4].value@) == ("entity_key"@, "7"@));
}

}

use super::*;

verus! {

fn row(start: u64, end: u64) -> (out: Contribution)
    ensures out.kind == ContributionKind::Lifecycle,
        out.coverage == Coverage::Missing,
        out.dimension == Dimension::Cpu,
        out.interval.start_ms == Number(start),
        out.interval.end_ms == Number(end),
        out.resource.id@.len() == 0 && out.resource.generation@.len() == 0,
        out.facts@.len() == 0,
{
    Contribution {
        dimension: Dimension::Cpu,
        resource: Resource { id: String::new(), generation: String::new() },
        interval: Interval { start_ms: Number(start), end_ms: Number(end) },
        kind: ContributionKind::Lifecycle,
        binding_revisions: Vec::new(),
        facts: Vec::new(),
        coverage: Coverage::Missing,
    }
}

pub fn check_lifecycle_membership() {
    let contribution = row(0, 20);
    let accepted = validate_contribution_membership(&contribution, Basis::Allocated, true, false);
    assert(accepted == Ok(()));
    let duplicate = validate_contribution_membership(&contribution, Basis::Allocated, true, true);
    assert(duplicate matches Err(reason) && reason@ == "unexpected_or_duplicate_contribution"@); // checks completeness_contract::contribution_membership_rule as validate_contribution_membership with check_lifecycle_membership in completeness_contract::completeness_indexes_keep_row_order_and_interval_boundaries
}

pub fn check_indexed_fact_membership() {
    proof { reveal_strlit(""); reveal_strlit("x"); }
    let facts = [FactRef {
        stream_id: String::new(),
        fact_id: String::new(),
        event_id: String::new(),
        event_digest: String::new(),
        evidence_revision: Number(1),
    }];
    assert(facts@.len() == 1);
    assert(facts@[0].fact_id@ =~= ""@);
    assert(""@.len() == 0 && "x"@.len() == 1);
    let present = find_fact(&facts, "");
    assert(present);
    let absent = find_fact(&facts, "x");
    assert(!absent); // checks completeness_contract::contains_fact as find_fact with check_indexed_fact_membership in completeness_contract::completeness_statement_text_and_collection_refusals
}

pub fn check_missing_fact_link() {
    let empty = validate_fact_links(&[], &[]);
    assert(empty == Ok(()));
    let missing = validate_fact_links(&[String::new()], &[]);
    assert(missing matches Err(reason) && reason@ == "unknown_fact_reference"@); // checks completeness_contract::fact_links_valid as validate_fact_links with check_missing_fact_link in completeness_contract::completeness_statement_text_and_collection_refusals
}

pub fn check_revision_order() {
    let increasing = valid_revisions(&[Number(1), Number(2)]);
    assert(increasing);
    let duplicate = valid_revisions(&[Number(2), Number(2)]);
    assert(!duplicate); // checks completeness_contract::revision_prefix as valid_revisions with check_revision_order in completeness_contract::completeness_indexes_keep_row_order_and_interval_boundaries
}

pub fn check_resource_generation() {
    proof { reveal_strlit("x"); }
    let original = Resource { id: String::new(), generation: String::new() };
    let different_generation = Resource { id: String::new(), generation: "x".to_owned() };
    assert(original.generation@.len() == 0);
    assert(different_generation.generation@ =~= "x"@);
    assert("x"@.len() == 1);
    let same = same_resource(&original, &original);
    assert(same);
    let distinct = same_resource(&original, &different_generation);
    assert(!distinct); // checks completeness_contract::resource_same as same_resource with check_resource_generation in completeness_contract::completeness_statement_text_and_collection_refusals
}

pub fn check_half_open_contribution_bounds() {
    let first = row(0, 10);
    let overlapping = row(9, 20);
    let adjacent = row(10, 20);
    assert(first.resource.id@ =~= overlapping.resource.id@);
    assert(first.resource.generation@ =~= overlapping.resource.generation@);
    let collision = overlaps(&first, &overlapping);
    assert(collision);
    let separate = overlaps(&first, &adjacent);
    assert(!separate); // checks completeness_contract::pair_overlaps as overlaps with check_half_open_contribution_bounds in completeness_contract::completeness_measured_residuals_allow_adjacency_and_refuse_overlap
}

}

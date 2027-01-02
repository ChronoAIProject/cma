use super::prepared_home_equal;
use fields::{
    agent_fields, origin_fields, reservation_fields, runtime_fields,
    sandbox_fields, workspace_fields,
};

verus! {

pub open spec fn observed_home<'a, 'b>(home: &'a Option<PreparedHome<'b>>) -> Option<&'a PreparedHome<'b>> {
    match home {
        Some(home) => Some(home),
        None => None,
    }
}

pub open spec fn prepared_reservation_equal(
    left: &ReservationObservation<'_>, right: &ReservationObservation<'_>,
) -> bool {
    &&& reservation_fields(left.record) == reservation_fields(right.record)
    &&& prepared_home_equal(observed_home(&left.home), observed_home(&right.home))
}

pub open spec fn prepared_lineage_equal(
    expected: LineageObservation<'_>, held: Option<LineageObservation<'_>>,
) -> bool {
    held matches Some(held)
        && reservation_fields(expected.lineage.reserved) == reservation_fields(held.lineage.reserved)
        && prepared_home_equal(observed_home(&expected.home), observed_home(&held.home))
        && expected.lineage.ownership_operation@ == held.lineage.ownership_operation@
        && workspace_fields(expected.lineage.workspace_profile) == workspace_fields(held.lineage.workspace_profile)
        && agent_fields(expected.lineage.agent_profile) == agent_fields(held.lineage.agent_profile)
}

pub open spec fn prepared_forward_lineage_equal(
    left: &ParentObservation<'_>, right: &ParentObservation<'_>,
    expected: LineageObservation<'_>, held: Option<LineageObservation<'_>>,
) -> bool {
    &&& prepared_lineage_equal(expected, held)
    &&& left.owner@ == right.owner@
    &&& origin_fields(left.origin) == origin_fields(right.origin)
    &&& sandbox_fields(left.profile) == sandbox_fields(right.profile)
    &&& prepared_home_equal(observed_home(&left.home), observed_home(&right.home))
}

pub open spec fn prepared_rollback_lineage_equal(
    left: &ParentObservation<'_>, right: &ParentObservation<'_>,
    expected: LineageObservation<'_>, held: LineageObservation<'_>,
) -> bool {
    &&& left.revision == right.revision
    &&& runtime_fields(left.runtime) == runtime_fields(right.runtime)
    &&& prepared_home_equal(observed_home(&left.home), observed_home(&right.home))
    &&& prepared_lineage_equal(expected, Some(held))
}

pub open spec fn prepared_reservation_rule(
    left: &ReservationObservation<'_>, right: &ReservationObservation<'_>, equal: bool,
) -> bool {
    equal == prepared_reservation_equal(left, right)
}

pub open spec fn prepared_lineage_rule(
    expected: LineageObservation<'_>, held: Option<LineageObservation<'_>>, equal: bool,
) -> bool {
    equal == prepared_lineage_equal(expected, held)
}

pub open spec fn prepared_forward_lineage_rule(
    left: &ParentObservation<'_>, right: &ParentObservation<'_>,
    expected: LineageObservation<'_>, held: Option<LineageObservation<'_>>, equal: bool,
) -> bool {
    equal == prepared_forward_lineage_equal(left, right, expected, held)
}

pub open spec fn prepared_rollback_lineage_rule(
    left: &ParentObservation<'_>, right: &ParentObservation<'_>,
    expected: LineageObservation<'_>, held: LineageObservation<'_>, equal: bool,
) -> bool {
    equal == prepared_rollback_lineage_equal(left, right, expected, held)
}

} // verus!

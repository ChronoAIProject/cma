use layer2_core::sandbox::{
    compare_forward_lineage, compare_lineage, compare_reservations, compare_rollback_lineage,
    field_values, observed_home, prepared_home_equal, prepared_lineage_equal, same_field,
    same_fields, Field, FieldValue, LineageObservation, ParentObservation, ReservationObservation,
};
use layer2_core::sandbox::prepared_lineage_fields::{
    agent_fields, origin_fields, reservation_fields, runtime_fields, workspace_fields,
    sandbox_fields,
};
use vstd::prelude::*;

verus! {

pub fn check_reservation_home(left: &ReservationObservation<'_>, right: &ReservationObservation<'_>)
    requires
        reservation_fields(left.record) == reservation_fields(right.record),
        left.home is Some, right.home is Some,
        left.home->0.released != right.home->0.released,
{
    let equal = compare_reservations(left, right);
    assert(!equal); // checks prepared_reservation_rule with prepared_lineage_client::check_reservation_home in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_reservation_ordered_tail(
    left: &ReservationObservation<'_>, right: &ReservationObservation<'_>,
)
    requires
        prepared_home_equal(observed_home(&left.home), observed_home(&right.home)),
        reservation_fields(left.record).len() < reservation_fields(right.record).len(),
{
    let equal = compare_reservations(left, right);
    assert(!equal);
}

pub fn check_lineage_missing(expected: LineageObservation<'_>) {
    let equal = compare_lineage(expected, None);
    assert(!equal); // checks prepared_lineage_rule with prepared_lineage_client::check_lineage_missing in prepared_lineage::retained_lineage_requires_presence_original_operation_and_full_owned_profiles
}

pub fn check_lineage_profiles(expected: LineageObservation<'_>, held: LineageObservation<'_>) {
    let ghost expected_ref = expected.lineage;
    let ghost held_ref = held.lineage;
    let ghost exact =
        reservation_fields(expected_ref.reserved) == reservation_fields(held_ref.reserved)
        && prepared_home_equal(observed_home(&expected.home), observed_home(&held.home))
        && expected_ref.ownership_operation@ == held_ref.ownership_operation@
        && workspace_fields(expected_ref.workspace_profile) == workspace_fields(held_ref.workspace_profile)
        && agent_fields(expected_ref.agent_profile) == agent_fields(held_ref.agent_profile);
    let equal = compare_lineage(expected, Some(held));
    assert(equal == exact);
}

pub fn check_forward(
    left: &ParentObservation<'_>, right: &ParentObservation<'_>,
    expected: LineageObservation<'_>, held: Option<LineageObservation<'_>>,
) {
    let ghost exact =
        prepared_lineage_equal(expected, held)
        && left.owner@ == right.owner@
        && origin_fields(left.origin) == origin_fields(right.origin)
        && sandbox_fields(left.profile) == sandbox_fields(right.profile)
        && prepared_home_equal(observed_home(&left.home), observed_home(&right.home));
    let equal = compare_forward_lineage(left, right, expected, held);
    assert(equal == exact); // checks prepared_forward_lineage_rule with prepared_lineage_client::check_forward in prepared_lineage::forward_and_rollback_bind_the_original_parent_fields_for_each_phase
}

pub fn check_rollback(
    left: &ParentObservation<'_>, right: &ParentObservation<'_>,
    expected: LineageObservation<'_>, held: LineageObservation<'_>,
) {
    let ghost exact =
        left.revision == right.revision
        && runtime_fields(left.runtime) == runtime_fields(right.runtime)
        && prepared_home_equal(observed_home(&left.home), observed_home(&right.home))
        && prepared_lineage_equal(expected, Some(held));
    let equal = compare_rollback_lineage(left, right, expected, held);
    assert(equal == exact); // checks prepared_rollback_lineage_rule with prepared_lineage_client::check_rollback in prepared_lineage::forward_and_rollback_bind_the_original_parent_fields_for_each_phase
}

pub fn check_field() {
    let missing = same_field(&Field::OptionalText(None), &Field::OptionalText(Some("")));
    let present = same_field(&Field::OptionalText(Some("")), &Field::OptionalText(Some("")));
    assert(!missing && present); // checks prepared_field_equality_rule with prepared_lineage_client::check_field in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_order_and_tail() {
    let one: &[Field<'_>] = &[Field::Number(1)];
    let both: &[Field<'_>] = &[Field::Number(1), Field::Number(2)];
    let reordered: &[Field<'_>] = &[Field::Number(2), Field::Number(1)];
    assert(field_values(one@).len() == 1);
    assert(field_values(both@).len() == 2);
    assert(field_values(both@)[0] == FieldValue::Number(1));
    assert(field_values(reordered@)[0] == FieldValue::Number(2));
    let missing_tail = same_fields(one, both);
    let wrong_order = same_fields(both, reordered);
    let equal = same_fields(both, both);
    assert(!missing_tail && !wrong_order && equal); // checks prepared_fields_equality_rule with prepared_lineage_client::check_order_and_tail in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

} // verus!

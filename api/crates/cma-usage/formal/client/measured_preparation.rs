use cma_usage::{
    incarnation_matches, incarnation_text_matches, incarnation_update, lifecycle_hold,
    lifecycle_slice, measured_bridge_update, measured_input_identity, Generation, Incarnation,
    Range,
};
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

verus! {

fn check_measured_input_identity(owner: &str) {
    let compared = measured_input_identity(["stream", owner, "sandbox"], ["stream", "owner", "sandbox"]);
    assert(compared <==> owner.spec_bytes() == "owner".spec_bytes()); // checks measured_input_identity_rule as export_measured_input_identity with check_measured_input_identity in measured_usage::measured_preparation_preserves_input_custody
    let exact = measured_input_identity(["stream", "owner", "sandbox"], ["stream", "owner", "sandbox"]);
    assert(exact);
    if owner.spec_bytes() != "owner".spec_bytes() {
        let denied = measured_input_identity(["stream", owner, "sandbox"], ["stream", "owner", "sandbox"]);
        assert(!denied);
    }
}

fn check_lifecycle_slice(gap: bool) {
    let (slice, hold) = lifecycle_slice(Range { from: 110, to: 181 }, Range { from: 120, to: 180 }, 120, gap);
    assert(slice.from == 120 && slice.to == 180 && (hold.is_none() <==> !gap)); // checks lifecycle_slice_rule as export_lifecycle_slice with check_lifecycle_slice in measured_usage::measured_preparation_preserves_input_custody
    let (_, contiguous) = lifecycle_slice(Range { from: 115, to: 153 }, Range { from: 120, to: 180 }, 120, false);
    let (_, missing) = lifecycle_slice(Range { from: 121, to: 180 }, Range { from: 120, to: 180 }, 120, false);
    assert(contiguous.is_none() && (missing matches Some(reason) && reason@ == "lifecycle_gap"@));
}

fn check_lifecycle_hold() {
    let full = lifecycle_hold(180, 180, Some("lifecycle_gap"));
    assert(full == Some("lifecycle_gap")); // checks lifecycle_hold_rule as export_lifecycle_hold with check_lifecycle_hold in measured_usage::measured_preparation_preserves_input_custody
    let partial = lifecycle_hold(179, 180, Some("logical_runtime_missing"));
    assert(partial matches Some(reason) && reason@ == "lifecycle_incomplete"@);
}

fn check_incarnation_text(other: &str) {
    let compared = incarnation_text_matches(Some("generation"), Some(other));
    assert(compared <==> other.spec_bytes() == "generation".spec_bytes()); // checks incarnation_text_rule as export_incarnation_text with check_incarnation_text in measured_usage::measured_preparation_preserves_input_custody
    let equal = incarnation_text_matches(None, None);
    let missing = incarnation_text_matches(None, Some("generation"));
    assert(equal && !missing);
}

fn check_incarnation() {
    let one = Incarnation { id: Some("runtime"), generation: Generation::Runtime(Some(1)) };
    let two = Incarnation { id: Some("runtime"), generation: Generation::Runtime(Some(2)) };
    let equal = incarnation_matches(one, one);
    let newer = incarnation_matches(one, two);
    assert(equal && !newer); // checks incarnation_rule as export_incarnation with check_incarnation in measured_usage::measured_preparation_preserves_input_custody
}

fn check_incarnation_update() {
    let one = Incarnation { id: Some("runtime"), generation: Generation::Runtime(Some(1)) };
    let missing = Incarnation { id: None, generation: Generation::Runtime(None) };
    let update = incarnation_update(one, missing);
    assert(!update.replace && (update.hold matches Some(reason) && reason@ == "mixed_runtime_incarnations"@)); // checks incarnation_update_rule as export_incarnation_update with check_incarnation_update in measured_usage::measured_preparation_preserves_input_custody
    let record = incarnation_update(missing, one);
    assert(record.replace && record.hold.is_none());
}

fn check_measured_bridge_update(identity: bool) {
    let action = measured_bridge_update(false, true, identity, true);
    assert(action.merge_residual && (action.hold.is_none() <==> identity)); // checks measured_bridge_update_rule as export_measured_bridge_update with check_measured_bridge_update in measured_usage::measured_preparation_preserves_input_custody
    let matched = measured_bridge_update(true, false, true, true);
    let wrong_physical = measured_bridge_update(false, true, true, false);
    assert(!matched.merge_residual && matched.hold.is_none());
    assert(wrong_physical.merge_residual
        && (wrong_physical.hold matches Some(reason) && reason@ == "resource_attribution_conflict"@));
}

}

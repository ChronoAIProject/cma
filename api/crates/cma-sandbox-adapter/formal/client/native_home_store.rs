use cma_sandbox_adapter::native_home_store_policy::*;
use vstd::prelude::*;

verus! {

pub fn native_and_legacy_scope_refusals_remain_distinct() {
    proof { reveal_strlit("native"); reveal_strlit("legacy"); reveal_strlit("foreign"); }
    let native = native_home_route(true, Some("native"), "native", Some("legacy"));
    let missing_native = native_home_route(true, None, "native", Some("legacy"));
    let foreign_native = native_home_route(true, Some("legacy"), "native", Some("legacy"));
    let legacy = native_home_route(false, Some("legacy"), "native", Some("legacy"));
    let missing_legacy = native_home_route(false, None, "native", Some("legacy"));
    let foreign_legacy = native_home_route(false, Some("foreign"), "native", Some("legacy"));
    assert(native is Native && missing_native is ForeignNative && foreign_native is ForeignNative && legacy is Legacy && missing_legacy is Legacy && foreign_legacy is ForeignLegacy); // checks native_home_route_rule with native_home_store::native_and_legacy_scope_refusals_remain_distinct in native_home_store::native_home_route_keeps_scope_and_inventory_distinct
}

pub fn both_real_provider_scopes_are_accepted() {
    proof { reveal_strlit("native"); reveal_strlit("legacy"); reveal_strlit("foreign"); }
    let native = native_home_accepts_scope("native", "native", Some("legacy"));
    let legacy = native_home_accepts_scope("legacy", "native", Some("legacy"));
    let absent = native_home_accepts_scope("legacy", "native", None);
    let foreign = native_home_accepts_scope("foreign", "native", Some("legacy"));
    assert(native && legacy && !absent && !foreign); // checks native_home_accepts_scope_rule with native_home_store::both_real_provider_scopes_are_accepted in native_home_store::native_home_route_keeps_scope_and_inventory_distinct
}

pub fn each_named_survivor_stops_before_the_next_lookup() {
    let claim = native_home_absence_step(NamedHomeStage::Claim, true);
    let member = native_home_absence_step(NamedHomeStage::Member, true);
    let volume = native_home_absence_step(NamedHomeStage::Volume, true);
    let read_member = native_home_absence_step(NamedHomeStage::Claim, false);
    let read_volume = native_home_absence_step(NamedHomeStage::Member, false);
    let absent = native_home_absence_step(NamedHomeStage::Volume, false);
    assert(claim is Pending && member is Pending && volume is Pending && read_member is ReadMember && read_volume is ReadVolume && absent is Absent); // checks native_home_absence_step_rule with native_home_store::each_named_survivor_stops_before_the_next_lookup in native_home_store::native_home_absence_stops_at_the_first_survivor
}

pub fn home_finality_requires_no_remaining_members() {
    let absent = native_home_members_absent(0);
    let remaining = native_home_members_absent(1);
    assert(absent && !remaining); // checks native_home_members_absent_rule with native_home_store::home_finality_requires_no_remaining_members in native_home_store::native_home_route_keeps_scope_and_inventory_distinct
}

pub fn receiptless_home_absence_requires_a_completed_inventory_miss() {
    let skipped = native_home_inventory_state(None);
    let hit = native_home_inventory_state(Some(true));
    let miss = native_home_inventory_state(Some(false));
    assert(skipped is NeedReceipt && hit is ClaimPending && miss is Absent); // checks native_home_inventory_state_rule with native_home_store::receiptless_home_absence_requires_a_completed_inventory_miss in native_home_store::native_home_route_keeps_scope_and_inventory_distinct
}

pub fn discovery_requires_the_exact_native_sandbox_resource_name() {
    proof { reveal_strlit("sandboxes"); reveal_strlit("sandboxclaims"); }
    let exact = native_home_resource_is_sandbox("sandboxes");
    let other = native_home_resource_is_sandbox("sandboxclaims");
    assert(exact && !other); // checks native_home_resource_rule with native_home_store::discovery_requires_the_exact_native_sandbox_resource_name in native_home_store::native_home_discovery_requires_the_sandbox_resource
}

pub fn zero_list_mode_refuses_receiptless_inventory() {
    let inventory = native_home_no_receipt_needs_inventory(false);
    let pending = native_home_no_receipt_needs_inventory(true);
    assert(inventory && !pending); // checks native_home_no_receipt_needs_inventory_rule with native_home_store::zero_list_mode_refuses_receiptless_inventory in native_home_store::native_home_route_keeps_scope_and_inventory_distinct
}

}

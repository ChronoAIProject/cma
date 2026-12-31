use cma_core_store::sandbox_transactions::launch_repair_receipt::rules::{
    launch_repair_guard_pending, launch_repair_guard_route, launch_repair_missing_field,
    launch_repair_parent_matches, GuardRoute,
};
use vstd::prelude::*;

verus! {
    pub fn managed_uses_the_same_guard(guard: &u64) {
        let managed = launch_repair_guard_route(true, Some(guard));
        let unmanaged = launch_repair_guard_route(false, Some(guard));
        let no_claim = launch_repair_guard_route::<u64>(true, None);
        let provided = launch_repair_guard_route::<u64>(false, None);
        let ghost exact = match managed {
            GuardRoute::Read(retained) => retained == guard,
            _ => false,
        };
        assert(exact && unmanaged is Refused && no_claim is Refused && provided is Provided); // checks launch_repair_guard_route_rule with launch_repair_receipt_client::managed_uses_the_same_guard in launch_repair_receipt::launch_receipt_rules_keep_refusal_and_order
    }

    pub fn accepts_only_pending_status(status: Option<&str>) {
        let observed = launch_repair_guard_pending(status);
        let pending = launch_repair_guard_pending(Some("guard_pending"));
        let settled = launch_repair_guard_pending(Some("settled"));
        proof { reveal_strlit("guard_pending"); reveal_strlit("settled"); }
        assert(pending && !settled && (observed <==> (status matches Some(value) && value@ == "guard_pending"@))); // checks launch_repair_guard_status_rule with launch_repair_receipt_client::accepts_only_pending_status in launch_repair_receipt::launch_receipt_rules_keep_refusal_and_order
    }

    pub fn selects_first_missing_field(field: &u64) {
        let all = [Some(field); 9];
        let sparse = [Some(field), None, Some(field), None, None, None, None, None, None];
        let first = launch_repair_missing_field(&sparse);
        let full = launch_repair_missing_field(&all);
        assert(first == Some(1usize) && full is None); // checks launch_repair_missing_field_rule with launch_repair_receipt_client::selects_first_missing_field in launch_repair_receipt::launch_receipt_rules_keep_refusal_and_order
    }

    pub fn requires_all_parent_evidence() {
        let all = launch_repair_parent_matches([true; 9], [true; 4]);
        let missing_issued = launch_repair_parent_matches(
            [false, true, true, true, true, true, true, true, true], [true; 4],
        );
        let uncleared = launch_repair_parent_matches([true; 9], [false, true, true, true]);
        assert(all && !missing_issued && !uncleared); // checks launch_repair_parent_matches_rule with launch_repair_receipt_client::requires_all_parent_evidence in launch_repair_receipt::launch_receipt_rules_keep_refusal_and_order
    }
}

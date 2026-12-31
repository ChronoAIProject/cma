use cma_runtime::indexed_deactivation_rules::*;
use vstd::prelude::*;

verus! {
    pub fn check_context(
        before: InventoryContext<'_>, after: InventoryContext<'_>,
    ) {
        let immutable = immutable_inventory_context_matches(before, after);
        assert(immutable ==> before.home@.len() == after.home@.len()); // checks immutable_inventory_context_rule as indexed-immutable-context with indexed_deactivation_rules_client::check_context in indexed_deactivation_rules::indexed_selection_contract
        let result = inventory_context_matches(before, after);
        assert(result ==> before.home@.len() == after.home@.len() && before.geometry@ == after.geometry@); // checks inventory_context_rule as indexed-deactivation-context with indexed_deactivation_rules_client::check_context in indexed_deactivation_rules::indexed_selection_contract
        let same = inventory_context_matches(before, before);
        assert(same);
        let accounting = &[1i64, 2, 3, 4, 5];
        let a = InventoryContext {
            store: b"store", generation: b"one", sandbox: b"box", home: b"home",
            roots: [b"state", b"data", b"transfer"], admission: b"fresh",
            accounting, geometry: &[4i64, 5, 6, 7],
        };
        let b = InventoryContext { home: b"other", ..a };
        proof {
            reveal_byteslit(b"home");
            reveal_byteslit(b"other");
        }
        assert(a.home@.len() != b.home@.len());
        let immutable_other = immutable_inventory_context_matches(a, b);
        assert(!immutable_other);
        let immutable_same = immutable_inventory_context_matches(a, a);
        assert(immutable_same);
        let other = inventory_context_matches(a, b);
        assert(!other);
    }

    pub fn check_context_counters(left: &[i64], right: &[i64]) {
        let equal = same_counters(left, right);
        assert(equal <==> left@ == right@); // checks inventory_counters_rule as indexed-deactivation-counters with indexed_deactivation_rules_client::check_context_counters in indexed_deactivation_rules::indexed_selection_contract
        let same = same_counters(&[7, 9], &[7, 9]);
        let a: &[i64] = &[7, 9];
        let b: &[i64] = &[9, 7];
        assert(a@[0] != b@[0]);
        let swapped = same_counters(a, b);
        assert(same && !swapped);
    }
}

verus! {
    use crate::enforcement::same_bytes;
    pub open spec fn immutable_inventory_context_rule(
        before: InventoryContext<'_>, after: InventoryContext<'_>, equal: bool,
    ) -> bool {
        equal <==> same_bytes(before.store@, after.store@)
            && same_bytes(before.generation@, after.generation@)
            && same_bytes(before.sandbox@, after.sandbox@)
            && same_bytes(before.home@, after.home@)
            && same_bytes(before.roots@[0]@, after.roots@[0]@)
            && same_bytes(before.roots@[1]@, after.roots@[1]@)
            && same_bytes(before.roots@[2]@, after.roots@[2]@)
            && same_bytes(before.admission@, after.admission@)
    }

    pub open spec fn inventory_context_rule(
        before: InventoryContext<'_>, after: InventoryContext<'_>, equal: bool,
    ) -> bool {
        equal <==> immutable_inventory_context_rule(before, after, true)
            && before.accounting@ == after.accounting@ && before.geometry@ == after.geometry@
    }

    pub open spec fn inventory_counters_rule(left: Seq<i64>, right: Seq<i64>, equal: bool) -> bool {
        equal <==> left == right
    }
}

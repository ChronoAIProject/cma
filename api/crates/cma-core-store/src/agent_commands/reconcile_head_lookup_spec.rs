verus! {
    pub open spec fn reconcile_head_lookup_rule(
        count: usize,
        maximum: usize,
        result: HeadLookup,
    ) -> bool {
        match result {
            HeadLookup::Reject => count > maximum,
            HeadLookup::Empty => count == 0,
            HeadLookup::Read => 1 <= count <= maximum,
        }
    }
}

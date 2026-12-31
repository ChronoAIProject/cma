verus! {
    pub open spec fn command_review_page_bounds_rule(
        after: u64,
        requested: usize,
        maximum: usize,
        bounds: Option<(i64, i64)>,
    ) -> bool {
        &&& bounds.is_some() <==> (
            1 <= requested <= maximum
            && requested as int + 1 <= i64::MAX as int
            && after as int <= i64::MAX as int
        )
        &&& bounds.is_some() ==> (
            bounds.unwrap().0 as int == after as int
            && bounds.unwrap().1 as int - requested as int == 1
        )
    }
}

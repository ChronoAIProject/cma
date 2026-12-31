verus! {
    pub open spec fn interruption_revisions_rule(current: u64, result: Option<(i64, u64)>) -> bool {
        &&& (result is Some) == (current <= i64::MAX)
        &&& (result is Some ==> (result->0).0 == current && (result->0).1 == current + 1)
    }

    pub open spec fn sole_operation_row_rule<T>(first: Option<T>, second: Option<T>, result: Result<Option<T>, ()>) -> bool {
        &&& (result is Ok) == (second is None)
        &&& (result is Ok ==> result->Ok_0 == first)
    }

    pub open spec fn queued_input_row_rule(
        cancellable: bool, editable: bool, listed: usize, capacity: usize, result: Result<bool, ()>,
    ) -> bool {
        let selected = cancellable && editable;
        let length = listed + if selected { 1int } else { 0int };
        &&& (result is Ok) == (length <= capacity)
        &&& (result is Ok ==> result->Ok_0 == selected)
    }
}

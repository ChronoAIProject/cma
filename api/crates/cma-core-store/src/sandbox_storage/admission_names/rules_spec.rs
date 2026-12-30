verus! {
    pub open spec fn unoccupied_name_rule<T, R>(
        candidate: T, live_row: Option<R>, choice: Option<T>,
    ) -> bool {
        &&& ((choice is None) <==> (live_row is Some))
        &&& match choice { Some(name) => name == candidate, None => true }
    }
}

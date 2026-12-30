verus! {
    pub open spec fn control_row_rule<T>(observed: Option<(bool, T)>, result: Row<T>) -> bool {
        match result {
            Row::Missing => observed.is_none(),
            Row::Empty => observed.is_some() && observed.unwrap().0,
            Row::Present(value) => observed == Some((false, value)),
        }
    }

    pub open spec fn control_lookup_rule<T>(target: Option<T>, result: Lookup<T>) -> bool {
        match result {
            Lookup::ResourceOnly => target.is_none(),
            Lookup::WithControl(observed) => target == Some(observed),
        }
    }
}

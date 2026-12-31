verus! {

pub open spec fn desktop_next_revision_rule(current: u64, next: Option<u64>) -> bool {
    &&& (next is None) <==> current == u64::MAX
    &&& next matches Some(value) ==> value == current + 1
}

pub open spec fn desktop_retire_floor_rule<T>(record: Option<T>, plan: Option<(T, bool)>) -> bool {
    &&& (plan is Some) <==> record is Some
    &&& plan matches Some((original, retired)) ==> record == Some(original) && retired
}

pub open spec fn desktop_observe_custody_rule(poisoned: bool, observe: bool) -> bool {
    observe <==> !poisoned
}

}

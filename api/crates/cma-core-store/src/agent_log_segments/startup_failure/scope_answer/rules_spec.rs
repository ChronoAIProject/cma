verus! {

pub open spec fn startup_scope_choice_rule<T>(current: T, lapsed: T, is_current: bool, answer: T) -> bool {
    answer == if is_current { current } else { lapsed }
}

} // verus!

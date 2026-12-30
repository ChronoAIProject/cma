verus! {

pub open spec fn retains_first(first_ns: u128, second_ns: u128, selected: bool) -> bool {
    selected == (first_ns as int >= second_ns as int)
}

}

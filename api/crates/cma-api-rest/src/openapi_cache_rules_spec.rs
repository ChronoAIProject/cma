verus! {

pub open spec fn openapi_warm_slots_rule<T>(full: &T, focused: &T, result: (&T, &T)) -> bool {
    result.0 == full && result.1 == focused
}

}

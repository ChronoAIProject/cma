verus! {

pub open spec fn lifecycle_generations_match_result(
    member_generation: u64, view_generation: u64, matched: bool,
) -> bool {
    !matched <==> member_generation != view_generation
}

pub open spec fn lifecycle_scope_windows_result(
    member_span_ns: i128, view_span_ns: i128, live: bool,
) -> bool {
    !live <==> member_span_ns <= 0 || view_span_ns <= 0
}

pub open spec fn lifecycle_lane_wake_result(revised: bool, requested: bool, wake: bool) -> bool {
    !wake <==> !revised || !requested
}

}

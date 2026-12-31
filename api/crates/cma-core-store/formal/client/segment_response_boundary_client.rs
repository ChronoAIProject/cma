use cma_core_store::segment_response_boundary::rules::{coordinate, plan, BoundaryScan};
use vstd::prelude::*;

verus! {
    fn check_plan(turn: u64, through: u64) {
        let both_overflow = plan(9223372036854775809, 9223372036854775810);
        assert(both_overflow == BoundaryScan::TurnOutsideBson); // checks response_scan_rule with segment_response_boundary_client::check_plan in segment_response_boundary::boundary_plan_preserves_read_bounds_and_error_precedence
        let exact = plan(7, 9223372036854775807);
        assert(exact == (BoundaryScan::Read { turn: 7, through: 9223372036854775807 }));
        let exhausted = plan(u64::MAX, u64::MAX);
        assert(exhausted == BoundaryScan::Exhausted);
        let result = plan(turn, through);
        if let BoundaryScan::Read { turn: lower, through: upper } = result {
            assert(lower as int == turn as int && upper as int == through as int && turn != through);
        }
    }

    fn check_coordinate(turn: u64, through: u64, observed: Option<i64>) {
        let repeated = coordinate(7, 9, Some(7));
        assert(repeated.is_none()); // checks response_coordinate_rule with segment_response_boundary_client::check_coordinate in segment_response_boundary::returned_coordinate_must_be_strictly_after_turn_and_within_boundary
        let last = coordinate(7, 9, Some(9));
        assert(last == Some(9u64));
        let result = coordinate(turn, through, observed);
        if let Some(next) = result {
            assert(turn < next <= through);
            assert(observed.is_some() && observed.unwrap() as int == next as int);
        }
    }
}

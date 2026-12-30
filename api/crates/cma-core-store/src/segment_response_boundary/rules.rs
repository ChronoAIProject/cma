#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoundaryScan {
    Exhausted,
    TurnOutsideBson,
    BoundaryOutsideBson,
    Read { turn: i64, through: i64 },
}

/// Skip an exhausted range, then require signed BSON bounds in filter order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures response_scan_rule(turn, through, result)))]
pub fn plan(turn: u64, through: u64) -> BoundaryScan {
    if turn == through {
        BoundaryScan::Exhausted
    } else if turn > i64::MAX as u64 {
        BoundaryScan::TurnOutsideBson
    } else if through > i64::MAX as u64 {
        BoundaryScan::BoundaryOutsideBson
    } else {
        BoundaryScan::Read {
            turn: turn as i64,
            through: through as i64,
        }
    }
}

/// Accept just the returned coordinate in the half-open interval (turn, through].
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures response_coordinate_rule(turn, through, observed, result)))]
pub fn coordinate(turn: u64, through: u64, observed: Option<i64>) -> Option<u64> {
    let observed = observed?;
    if observed < 0 || observed as u64 <= turn || observed as u64 > through {
        return None;
    }
    Some(observed as u64)
}

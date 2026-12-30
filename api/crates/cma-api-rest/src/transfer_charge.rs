//! The share of a route's upload budget charged to a single buffer.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("transfer_charge_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ROUTE_UNITS: usize = 400;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const FULL: u64 = (ROUTE_UNITS / 2) as u64;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const MIN_UPLOAD: u64 = (ROUTE_UNITS / 100) as u64;

/// Round up to the least number of units that covers the buffer, with a four-unit floor.
/// All upload callers pass a positive maximum below 45 MiB.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires 0 < max, (max as int) * 200 <= u64::MAX,
    ensures transfer_units_rule(size, max, result)
))]
pub fn transfer_units(size: Option<usize>, max: usize) -> u32 {
    let bytes = match size {
        Some(bytes) if bytes < max => bytes,
        _ => max,
    };
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(FULL == 200 && MIN_UPLOAD == 4);
        assert(bytes as int == clamped_bytes(size, max));
    }
    let scaled = bytes as u64 * FULL;
    let width = max as u64;
    let whole = scaled / width;
    let remainder = scaled % width;
    let units = if remainder == 0 { whole } else { whole + 1 };
    #[cfg(verus_keep_ghost)]
    proof! {
        charge_rounding(scaled as int, width as int);
        if units < MIN_UPLOAD {
            assert((units as int) * width <= 4 * width) by(nonlinear_arith)
                requires 0 <= units < 4, width > 0,
            {}
        }
    }
    if units < MIN_UPLOAD {
        MIN_UPLOAD as u32
    } else {
        units as u32
    }
}

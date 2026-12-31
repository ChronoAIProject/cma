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
    ::vstd::prelude::proof! {
        assert(FULL == 200 && MIN_UPLOAD == 4);
        assert(bytes as int == clamped_bytes(size, max));
    }
    let scaled = bytes as u64 * FULL;
    let width = max as u64;
    let whole = scaled / width;
    let remainder = scaled % width;
    let units = if remainder == 0 { whole } else { whole + 1 };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn charge_rounding(scaled: int, width: int)
            requires 0 <= scaled <= 200 * width, width > 0,
            ensures ({
                let units = scaled / width + if scaled % width == 0 { 0int } else { 1int };
                0 <= units <= 200 && scaled <= units * width && (units - 1) * width < scaled
            }),
        {
            vstd::arithmetic::div_mod::lemma_fundamental_div_mod(scaled, width);
            let whole = scaled / width;
            let rest = scaled % width;
            assert(0 <= rest < width);
            assert(scaled == whole * width + rest) by(nonlinear_arith)
                requires scaled == width * whole + rest,
            {}
            let units = whole + if rest == 0 { 0int } else { 1int };
            assert(0 <= units <= 200) by(nonlinear_arith)
                requires scaled == whole * width + rest, 0 <= scaled <= 200 * width,
                    0 <= rest < width, width > 0, units == whole + if rest == 0 { 0int } else { 1int },
            {}
            assert(scaled <= units * width && (units - 1) * width < scaled) by(nonlinear_arith)
                requires scaled == whole * width + rest, 0 <= rest < width,
                    units == whole + if rest == 0 { 0int } else { 1int },
            {}
        }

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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum TransferAttempt<P> {
    Immediate(P),
    Queue(u32),
}

/// Preserve an immediate permit or the exact unit charge for the bounded queue.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures transfer_attempt_rule(units, immediate, result)))]
pub fn transfer_attempt<P,E>(units: u32, immediate: Result<P,E>) -> TransferAttempt<P> {
    match immediate {
        Ok(permit) => TransferAttempt::Immediate(permit),
        Err(_) => TransferAttempt::Queue(units),
    }
}

/// Queue admission requires an original waiter permit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures transfer_waiter_rule(observed, result)))]
pub fn transfer_waiter<W,E>(observed: Result<W,E>) -> Option<W> {
    match observed {
        Ok(waiter) => Some(waiter),
        Err(_) => None,
    }
}

/// A completed queued acquisition returns its exact permit; failure or timeout does not.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures transfer_wait_result_rule(observed, result)))]
pub fn transfer_wait_result<P,E,D>(observed: Result<Result<P,E>,D>) -> Option<P> {
    match observed {
        Ok(Ok(permit)) => Some(permit),
        _ => None,
    }
}

/// Sixteen fixed file operations fit in the same route budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures transfer_operation_rule(result)))]
pub fn transfer_operation_units() -> u32 {
    (ROUTE_UNITS / 16) as u32
}

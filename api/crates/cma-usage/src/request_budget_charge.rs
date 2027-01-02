//! Validate a shared request charge before forming the MongoDB update.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("request_budget_charge_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RequestBudgetCharge {
    pub interval_ms: i64,
    pub tolerance_ms: i64,
    pub increment_ms: i64,
    pub retention_ms: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures request_budget_charge_rule(rate, burst, tokens, result)))]
pub fn request_budget_charge(rate: u32, burst: u32, tokens: u32) -> Option<RequestBudgetCharge> {
    if rate == 0 || tokens == 0 || tokens > burst {
        return None;
    }
    let interval = 1 + (59_999 / rate) as i64;
    #[cfg(verus_keep_ghost)]
    vstd::prelude::proof! {
        vstd::arithmetic::div_mod::lemma_div_is_ordered_by_denominator(59_999, 1, rate as int);
        assert(1 <= interval <= 60_000);
        assert(0 <= interval as int * burst as int <= 60_000 * u32::MAX) by(nonlinear_arith)
            requires 1 <= interval <= 60_000, 0 <= burst <= u32::MAX;
        assert(0 <= interval as int * (burst as int - tokens as int) <= 60_000 * u32::MAX) by(nonlinear_arith)
            requires 1 <= interval <= 60_000, 0 <= tokens <= burst <= u32::MAX;
        assert(0 <= interval as int * tokens as int <= 60_000 * u32::MAX) by(nonlinear_arith)
            requires 1 <= interval <= 60_000, 0 <= tokens <= u32::MAX;
    }
    let debt = interval * burst as i64 + 60_000;
    Some(RequestBudgetCharge {
        interval_ms: interval,
        tolerance_ms: interval * (burst - tokens) as i64,
        increment_ms: interval * tokens as i64,
        retention_ms: if debt > 120_000 { debt } else { 120_000 },
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RequestBudgetMode {
    Minute,
    Prepaid,
    Lifecycle { burst: u32 },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures request_budget_mode_rule(mode, rate, result)))]
pub fn request_budget_mode(mode: &RequestBudgetMode, rate: u32) -> (u32, u32, bool, bool) {
    match mode {
        RequestBudgetMode::Lifecycle { burst } => (rate, *burst, true, false),
        RequestBudgetMode::Minute => {
            let rate = if rate == 0 { 1 } else { rate };
            (rate, rate, false, false)
        }
        RequestBudgetMode::Prepaid => {
            let rate = if rate == 0 { 1 } else { rate };
            (rate, rate, false, true)
        }
    }
}

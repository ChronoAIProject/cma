verus! {

pub open spec fn request_budget_charge_rule(
    rate: u32, burst: u32, tokens: u32, result: Option<RequestBudgetCharge>,
) -> bool {
    if rate == 0 || tokens == 0 || tokens > burst {
        result is None
    } else {
        let interval = 1 + 59_999int / rate as int;
        let debt = interval * burst as int + 60_000;
        match result {
            Some(charge) => {
                &&& charge.interval_ms as int == interval
                &&& charge.tolerance_ms as int == interval * (burst as int - tokens as int)
                &&& charge.increment_ms as int == interval * tokens as int
                &&& charge.retention_ms as int == if debt > 120_000 { debt } else { 120_000 }
            },
            None => false,
        }
    }
}


pub open spec fn request_budget_mode_rule(
    mode: &RequestBudgetMode, rate: u32, result: (u32, u32, bool, bool),
) -> bool {
    let normalized = if rate == 0 { 1u32 } else { rate };
    match mode {
        RequestBudgetMode::Lifecycle { burst } => result == (rate, *burst, true, false),
        RequestBudgetMode::Minute => result == (normalized, normalized, false, false),
        RequestBudgetMode::Prepaid => result == (normalized, normalized, false, true),
    }
}

}

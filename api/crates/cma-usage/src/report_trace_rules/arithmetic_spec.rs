verus! {

pub open spec fn recorded_micros_rule(measured: u128, recorded: u64) -> bool {
    recorded as int == measured as int % 18_446_744_073_709_551_616
}

pub open spec fn checked_sample_rule(before: u64, increment: u64, result: Option<u64>) -> bool {
    let sum = before as int + increment as int;
    &&& result.is_some() <==> sum <= u64::MAX
    &&& result matches Some(value) ==> value == sum
}

pub open spec fn elapsed_fields_rule(total: u64, stage_total: u64, fields: (u64, u64)) -> bool {
    let report_ms = fields.0 as int;
    let other_us = fields.1 as int;
    &&& report_ms * 1000 <= total < (report_ms + 1) * 1000
    &&& other_us == if total >= stage_total { total as int - stage_total } else { 0 }
}

}

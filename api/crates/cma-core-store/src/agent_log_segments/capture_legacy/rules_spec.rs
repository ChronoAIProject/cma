verus! {

pub open spec fn legacy_capture_admission_rule(through: u64, max: u64, result: bool) -> bool {
    result <==> through <= max
}

pub open spec fn legacy_capture_row_rule(
    agent: &str, observed: &str, count: i64, sequence: u64, through: u64, max: i64,
    result: Option<i64>,
) -> bool {
    let next = count as int + 1;
    let valid = agent@ == observed@ && 0 <= next <= max && sequence as int == next && sequence <= through;
    match result {
        Some(position) => valid && position as int == next,
        None => !valid,
    }
}

pub open spec fn legacy_capture_complete_rule(count: i64, through: u64, result: bool) -> bool {
    result <==> count as int == through as int
}

pub open spec fn includes_maximum(left: u64, right: u64, value: u64) -> bool {
    left <= value && right <= value && (value == left || value == right)
}

pub open spec fn legacy_capture_generation_rule(
    opened: u64, retired: u64, event: Generation, result: (u64, u64),
) -> bool {
    match event {
        Generation::Opened(value) => includes_maximum(opened, value, result.0) && result.1 == retired,
        Generation::Retired(value) => includes_maximum(retired, value, result.1) && result.0 == opened,
        Generation::Other => result == (opened, retired),
    }
}

pub open spec fn legacy_observed_row_rule(row: Option<&[u8]>, result: Option<usize>) -> bool {
    match (row, result) {
        (Some(bytes), Some(size)) => size as int == bytes@.len(),
        (None, None) => true,
        _ => false,
    }
}

}

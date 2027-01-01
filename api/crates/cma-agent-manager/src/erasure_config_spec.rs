verus! {

pub open spec fn decimal_value(raw: Seq<u8>, end: int) -> int
    decreases end
{
    if end <= 0 {
        0
    } else {
        10 * decimal_value(raw, end - 1) + raw[end - 1] - 48
    }
}

pub open spec fn drain_rule(raw: Seq<u8>, result: Option<u64>) -> bool {
    let value = decimal_value(raw, raw.len() as int);
    let admissible = 3 <= raw.len() <= 5 && raw[0] != b'0'
        && (forall|position: int| 0 <= position < raw.len()
            ==> 48 <= #[trigger] raw[position] <= 57)
        && 120 <= value <= 86400;
    match result {
        Some(delay) => admissible && delay as int == value,
        None => !admissible,
    }
}

}

use vstd::std_specs::iter::IteratorSpec;

verus! {

pub open spec fn required_value_rule(value: Option<String>, selected: Option<String>) -> bool {
    match value {
        None => selected.is_none(),
        Some(raw) => selected == if crate::config_list_decision::config_whitespace(raw@, 0, raw@.len() as int) {
            None
        } else {
            Some(raw)
        },
    }
}

pub open spec fn unsigned_interval_rule(value: u64, minimum: u64, maximum: u64, allowed: bool) -> bool {
    allowed <==> minimum <= value <= maximum
}

pub open spec fn optional_unsigned_setting_rule(
    raw: Option<&[u8]>,
    default: u64,
    minimum: u64,
    maximum: u64,
    value: Option<u64>,
) -> bool {
    match raw {
        None => value == Some(default),
        Some(bytes) => (unsigned_decimal_rule(bytes@, false, None) && value.is_none())
            || exists|parsed: u64| #[trigger] unsigned_decimal_rule(bytes@, false, Some(parsed))
                && value == if minimum <= parsed <= maximum { Some(parsed) } else { None },
    }
}

pub open spec fn unsigned_start(raw: Seq<u8>, allow_plus: bool) -> int {
    if allow_plus && raw.len() > 0 && raw[0] == 43 { 1 } else { 0 }
}

pub open spec fn unsigned_value(raw: Seq<u8>, start: int, end: int) -> int
    decreases end - start
{
    if end <= start { 0 } else { 10 * unsigned_value(raw, start, end - 1) + raw[end - 1] as int - 48 }
}

pub open spec fn unsigned_digits(raw: Seq<u8>, start: int) -> bool {
    forall|i: int| start <= i < raw.len() ==> 48 <= #[trigger] raw[i] <= 57
}

pub open spec fn unsigned_decimal_rule(raw: Seq<u8>, allow_plus: bool, result: Option<u64>) -> bool {
    let start = unsigned_start(raw, allow_plus);
    let value = unsigned_value(raw, start, raw.len() as int);
    let valid = start < raw.len() && unsigned_digits(raw, start) && 0 <= value <= u64::MAX;
    match result {
        Some(number) => valid && number as int == value,
        None => !valid,
    }
}

pub open spec fn service_id_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == 45 || byte == 46 || byte == 95
}

pub open spec fn service_id_token_rule(token: Seq<u8>, allowed: bool) -> bool {
    allowed == (1 <= token.len() <= 128
        && (forall|i: int| 0 <= i < token.len() ==> service_id_byte(#[trigger] token[i])))
}

pub open spec fn positive_u32_rule(value: u64, minimum: u32, selected: Result<u32, UnsignedRefusal>) -> bool {
    let in_range = minimum as int <= value as int <= u32::MAX as int;
    match selected {
        Ok(count) => in_range && 1 <= count && count as int == value as int,
        Err(UnsignedRefusal::OutsideRange) => !in_range,
        Err(UnsignedRefusal::Zero) => in_range && value == 0,
        Err(UnsignedRefusal::Unrepresentable) => false,
    }
}

pub open spec fn bounded_usize_rule(
    value: u64, minimum: usize, maximum: usize, selected: Result<usize, UnsignedRefusal>,
) -> bool {
    let in_width = value as int <= usize::MAX as int;
    let in_range = minimum as int <= value as int <= maximum as int;
    match selected {
        Ok(count) => in_width && in_range && count as int == value as int,
        Err(UnsignedRefusal::OutsideRange) => in_width && !in_range,
        Err(UnsignedRefusal::Unrepresentable) => !in_width,
        Err(UnsignedRefusal::Zero) => false,
    }
}

pub open spec fn positive_u32_setting_rule(
    raw: Seq<u8>, minimum: u32, selected: Result<u32, UnsignedRefusal>,
) -> bool {
    (unsigned_decimal_rule(raw, true, None) && selected == Err(UnsignedRefusal::Unrepresentable))
        || exists|value: u64| #[trigger] unsigned_decimal_rule(raw, true, Some(value))
            && positive_u32_rule(value, minimum, selected)
}

pub open spec fn bounded_usize_setting_rule(
    raw: Seq<u8>, minimum: usize, maximum: usize, selected: Result<usize, UnsignedRefusal>,
) -> bool {
    (unsigned_decimal_rule(raw, true, None) && selected == Err(UnsignedRefusal::Unrepresentable))
        || exists|value: u64| #[trigger] unsigned_decimal_rule(raw, true, Some(value))
            && bounded_usize_rule(value, minimum, maximum, selected)
}

pub open spec fn backup_limit_width_rule(value: u64, selected: Option<u16>) -> bool {
    match selected {
        None => value as int > u16::MAX as int,
        Some(count) => count as int == value as int,
    }
}

pub open spec fn service_id_count_rule(count: usize, allowed: bool) -> bool {
    allowed <==> 1 <= count <= 64
}

pub open spec fn policy_bytes_rule(bytes: usize, allowed: bool) -> bool {
    allowed <==> bytes <= 65536
}

}

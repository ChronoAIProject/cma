verus! {

pub open spec fn required_value_rule<T>(value: Option<T>, nonblank: bool, selected: Option<T>) -> bool {
    match selected {
        Some(_) => nonblank && selected == value,
        None => !nonblank || value.is_none(),
    }
}

pub open spec fn unsigned_interval_rule(value: u64, minimum: u64, maximum: u64, allowed: bool) -> bool {
    allowed <==> minimum <= value <= maximum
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

pub open spec fn service_id_count_rule(count: usize, allowed: bool) -> bool {
    allowed <==> 1 <= count <= 64
}

pub open spec fn policy_bytes_rule(bytes: usize, allowed: bool) -> bool {
    allowed <==> bytes <= 65536
}

}

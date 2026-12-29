verus! {

use vstd::string::StringSliceAdditionalSpecFns;

// Read positional decimal digits in mathematical integers, with no machine bound.
pub open spec fn decimal_value(bytes: Seq<u8>, start: int, prefix: int) -> Option<int>
    decreases bytes.len() - start
{
    if start < 0 || start > bytes.len() {
        None
    } else if start == bytes.len() {
        Some(prefix)
    } else if 48 <= bytes[start] <= 57 {
        decimal_value(bytes, start + 1, prefix * 10 + bytes[start] as int - 48)
    } else {
        None
    }
}

pub open spec fn decoded_decimal_bytes(bytes: Seq<u8>) -> Option<u64> {
    match decimal_value(bytes, 0, 0) {
        Some(value) if bytes.len() > 0 && (bytes.len() == 1 || bytes[0] != 48)
            && 0 <= value <= u64::MAX as int => Some(value as u64),
        _ => None,
    }
}

pub open spec fn decimal_cursor_rule(bytes: Seq<u8>, result: Option<u64>) -> bool {
    result == decoded_decimal_bytes(bytes)
}

pub open spec fn decimal_string_rule(value: &str, result: Option<u64>) -> bool {
    decimal_cursor_rule(value.spec_bytes(), result)
}

pub open spec fn decoded_decimal(value: &str) -> Option<u64> {
    decoded_decimal_bytes(value.spec_bytes())
}

pub open spec fn response_id_fields_rule<'a>(
    agent: &'a str, turn: &str,
) -> Option<(&'a str, u64)> {
    let bytes = agent.spec_bytes();
    if bytes.len() > 4 && bytes.take(4) == seq![b'a', b'g', b't', b'_'] {
        match decoded_decimal(turn) {
            Some(n) if n > 0 => Some((agent, n)),
            _ => None,
        }
    } else {
        None
    }
}

proof fn decimal_never_shrinks(bytes: Seq<u8>, start: int, prefix: int)
    requires 0 <= start <= bytes.len(), prefix >= 0
    ensures decimal_value(bytes, start, prefix).is_some()
        ==> decimal_value(bytes, start, prefix).unwrap() >= prefix
    decreases bytes.len() - start
{
    if start < bytes.len() && 48 <= bytes[start] <= 57 {
        decimal_never_shrinks(bytes, start + 1, prefix * 10 + bytes[start] as int - 48);
    }
}

}

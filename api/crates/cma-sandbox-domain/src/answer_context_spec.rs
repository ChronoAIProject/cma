verus! {

pub open spec fn answer_context_coordinates_rule(turn: u64, answer: u64, valid: bool) -> bool {
    valid == (0 < turn < answer && (answer as int) <= 9_223_372_036_854_775_807)
}

pub open spec fn decimal_has_canonical_start(bytes: Seq<u8>) -> bool {
    bytes.len() > 0 && (bytes.len() == 1 || bytes[0] != b'0')
}

pub open spec fn decimal_digits(bytes: Seq<u8>, count: nat) -> bool {
    forall|i: int| 0 <= i < count ==> b'0' <= #[trigger] bytes[i] <= b'9'
}

pub open spec fn answer_decimal_value(bytes: Seq<u8>, count: nat) -> int
    decreases count,
{
    if count == 0 {
        0
    } else {
        answer_decimal_value(bytes, (count - 1) as nat) * 10 + bytes[count as int - 1] as int - b'0' as int
    }
}

pub open spec fn answer_sequence_decimal_rule(input: Seq<char>, result: Option<u64>) -> bool {
    let bytes = vstd::utf8::encode_utf8(input);
    let value = answer_decimal_value(bytes, bytes.len());
    let valid = decimal_has_canonical_start(bytes)
        && decimal_digits(bytes, bytes.len())
        && 0 <= value <= u64::MAX as int;
    match result {
        Some(decoded) => valid && decoded as int == value,
        None => !valid,
    }
}

}

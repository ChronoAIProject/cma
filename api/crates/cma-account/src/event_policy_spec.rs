verus! {

pub open spec fn event_decimal_power(n: nat) -> int
    decreases n
{
    if n == 0 { 1 } else { 10 * event_decimal_power((n - 1) as nat) }
}

pub open spec fn event_decimal_value(digits: Seq<u8>) -> int
    decreases digits.len()
{
    if digits.len() == 0 {
        0
    } else {
        10 * event_decimal_value(digits.drop_last()) + (digits.last() as int - 48)
    }
}

pub open spec fn event_sequence_decimal_rule(value: u64, width: u8, digits: Seq<u8>) -> bool {
    &&& digits.len() == width
    &&& (forall|i: int| 0 <= i < digits.len() ==> 48 <= #[trigger] digits[i] <= 57)
    &&& event_decimal_value(digits) == value as int
}

pub open spec fn event_envelope_rule(
    id: &str,
    sequence: u64,
    schema: i64,
    expiry: Option<&str>,
    result: EventEnvelope<'_>,
) -> bool {
    &&& result.deletion_id == id
    &&& result.separator@ == ":"@
    &&& result.schema_version == schema
    &&& result.expiry == expiry
    &&& event_sequence_decimal_rule(sequence, 20, result.sequence@)
}

pub open spec fn event_digit_append_rule(prefix: Seq<u8>, digit: u8, result: Seq<u8>) -> bool {
    &&& result =~= prefix.push(digit)
    &&& event_decimal_value(result) == 10 * event_decimal_value(prefix) + digit as int - 48
}




}

verus! {
pub open spec fn ascii_decimal_byte(byte: u8) -> bool { 48 <= byte <= 57 }

pub open spec fn ascii_decimal_sequence(bytes: Seq<u8>) -> bool {
    forall |i: int| 0 <= i < bytes.len() ==> ascii_decimal_byte(#[trigger] bytes[i])
}

pub open spec fn decimal_bytes_value(bytes: Seq<u8>) -> int
    decreases bytes.len(),
{
    if bytes.len() == 0 { 0 } else { 10 * decimal_bytes_value(bytes.drop_last()) + bytes.last() as int - 48 }
}

pub open spec fn decimal_successor_rule(bytes: Seq<u8>) -> Option<u64> {
    let value = decimal_bytes_value(bytes);
    if bytes.len() > 0 && bytes[0] != b'0' && ascii_decimal_sequence(bytes) && 1 < value <= u64::MAX {
        Some(value as u64)
    } else {
        None
    }
}

pub open spec fn decimal_chars_value(chars: Seq<char>) -> int
    decreases chars.len(),
{
    if chars.len() == 0 { 0 } else { 10 * decimal_chars_value(chars.drop_last()) + chars.last() as int - 48 }
}

pub open spec fn unsigned_decimal_text_rule(value: u64, text: Seq<char>) -> bool {
    &&& text.len() > 0
    &&& (text.len() == 1 || text[0] != '0')
    &&& forall |i: int| 0 <= i < text.len() ==> '0' <= #[trigger] text[i] <= '9'
    &&& decimal_chars_value(text) == value
}

pub open spec fn unsigned_decimal_representation(value: u64) -> Seq<char>
    decreases value,
{
    let digit = ((48 + value % 10) as u8) as char;
    if value < 10 { seq![digit] } else { unsigned_decimal_representation(value / 10).push(digit) }
}

pub open spec fn decimal_text_encoding(value: u64, text: Seq<char>) -> bool {
    text == unsigned_decimal_representation(value)
}

pub open spec fn parse_process_id_rule(prefix: Seq<u8>, id: Seq<u8>) -> Option<u64> {
    let tail = id.skip(prefix.len() as int);
    if id.len() > 256 || id.len() < prefix.len() || id.take(prefix.len() as int) != prefix {
        None
    } else if tail.len() == 2 && tail[0] == b'v' && tail[1] == b'1' {
        Some(1)
    } else if tail.len() >= 3 && tail[tail.len() - 3] == b':'
        && tail[tail.len() - 2] == b'v' && tail[tail.len() - 1] == b'1' {
        decimal_successor_rule(tail.take(tail.len() as int - 3))
    } else {
        None
    }
}

}

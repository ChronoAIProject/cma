verus! {

pub open spec fn checkpoint_uses_parts_rule(size: u64, parts: bool) -> bool {
    parts == (size > PART_BYTES)
}

pub open spec fn part_size_digit(byte: u8) -> bool {
    b'0' <= byte <= b'9'
}

pub open spec fn part_size_digits(raw: Seq<u8>) -> bool {
    forall |i: int| 0 <= i < raw.len() ==> part_size_digit(#[trigger] raw[i])
}

pub open spec fn part_size_decimal(raw: Seq<u8>) -> int
    decreases raw.len(),
{
    if raw.len() == 0 { 0 } else { 10 * part_size_decimal(raw.drop_last()) + raw.last() as int - 48 }
}

pub open spec fn checkpoint_part_size_rule(raw: Seq<u8>, maximum: u64, size: Option<u64>) -> bool {
    let decoded = part_size_decimal(raw);
    size == if raw.len() > 0 && raw[0] != b'0' && part_size_digits(raw)
        && PART_BYTES < decoded <= maximum {
        Some(decoded as u64)
    } else {
        None
    }
}

}

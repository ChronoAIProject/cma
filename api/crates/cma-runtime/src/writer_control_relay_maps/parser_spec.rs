use crate::enforcement::{matches_at, response_contains_rule};

verus! {

pub open spec fn writer_mapping_line_rule(line: &[u8], valid: bool) -> bool {
    valid <==> line@.len() > 0 && line@[0] != b' '
        && (forall|at: int| 0 <= at < line@.len() ==> #[trigger] line@[at] != b'\r' && line@[at] != 0)
}

pub open spec fn writer_mapping_range_rule(start: u64, end: u64, valid: bool) -> bool {
    !valid <==> end <= start
}

pub open spec fn writer_mapping_perms_rule(permissions: [u8; 4], valid: bool) -> bool {
    let path = permissions@;
    let allowed = seq![set![b'r', b'-'], set![b'w', b'-'], set![b'x', b'-'], set![b'p', b's']];
    valid <==> (forall|index: int| 0 <= index < 4 ==> allowed[index].contains(#[trigger] path[index]))
}

pub open spec fn writer_backing_name_rule(inode: u64, path: &[u8], valid: bool) -> bool {
    !valid <==> inode > 0 && path@.len() == 0
}

pub open spec fn writer_mapping_content_rule(line: &[u8], offset: usize) -> bool {
    &&& offset <= line@.len()
    &&& offset < line@.len() ==> line@[offset as int] != b' '
    &&& forall|at: int| 0 <= at < offset ==> #[trigger] line@[at] == b' '
}

pub open spec fn writer_mapping_field_rule(line: &[u8], field: Option<(usize, usize)>) -> bool {
    &&& (field is None) <==> (forall|at: int| 0 <= at < line@.len() ==> #[trigger] line@[at] == b' ')
    &&& field matches Some((start, end)) ==> {
        &&& start < end <= line@.len()
        &&& writer_mapping_content_rule(line, start)
        &&& end < line@.len() ==> line@[end as int] == b' '
        &&& forall|at: int| start <= at < end ==> #[trigger] line@[at] != b' '
    }
}

pub open spec fn writer_mapping_body_rule(maps: &[u8], end: usize) -> bool {
    let len = maps@.len();
    end as int == len - if len > 0 && maps@[len - 1] == b'\n' { 1int } else { 0int }
}

pub open spec fn writer_aux_layout_rule(bytes: usize, pair: usize, valid: bool) -> bool {
    valid <==> (0 < pair <= bytes && bytes % pair == 0)
}

pub open spec fn writer_aux_terminator_rule(pair: &[u8], terminal: bool) -> bool {
    terminal <==> (forall|at: int| 0 <= at < pair@.len() ==> #[trigger] pair@[at] == 0)
}

pub open spec fn writer_aux_entry_rule(key: usize, previous: Option<u64>, action: WriterAuxEntry) -> bool {
    &&& (action is Keep) <==> key != 0 && key != 7
    &&& (action is ReadLoader) <==> key == 7 && previous is None
}

pub open spec fn writer_aux_loader_rule(previous: Option<u64>, base: Option<u64>) -> bool {
    &&& (base is None) <==> (previous is None || previous == Some(0))
    &&& (base is Some) ==> base == previous
}

pub open spec fn writer_device_projection_rule(raw: u64, device: (u64, u64)) -> bool {
    &&& device.0 & 0xfff == (raw & 0xfff00) >> 8
    &&& device.0 >> 12 == raw >> 44
    &&& device.1 & 0xff == raw & 0xff
    &&& device.1 >> 8 == raw >> 20
}

}

verus! {

pub open spec fn writer_base(hex: bool) -> u128 {
    if hex { 16 } else { 10 }
}

pub open spec fn writer_digit_value(byte: u8, hex: bool) -> Option<int> {
    if b'0' <= byte <= b'9' {
        Some(byte - b'0')
    } else if hex && b'A' <= byte <= b'F' {
        Some(byte - b'A' + 10)
    } else if hex && b'a' <= byte <= b'f' {
        Some(byte - b'a' + 10)
    } else {
        None
    }
}

pub open spec fn writer_digit_rule(byte: u8, hex: bool, digit: Option<u8>) -> bool {
    &&& (digit is None) <==> writer_digit_value(byte, hex) is None
    &&& digit matches Some(value) ==> writer_digit_value(byte, hex) == Some(value as int)
}

pub open spec fn writer_numeric_bytes(bytes: Seq<u8>, hex: bool) -> bool {
    forall|at: int| 0 <= at < bytes.len() ==> writer_digit_value(#[trigger] bytes[at], hex) is Some
}

pub open spec fn writer_number_value(bytes: Seq<u8>, hex: bool) -> int
    decreases bytes.len()
{
    if bytes.len() == 0 {
        0
    } else {
        writer_number_value(bytes.drop_last(), hex) * writer_base(hex) as int
            + writer_digit_value(bytes.last(), hex).unwrap_or(0)
    }
}

pub proof fn writer_number_prefix_bound(bytes: Seq<u8>, prefix: int, hex: bool)
    requires 0 <= prefix <= bytes.len(), writer_numeric_bytes(bytes, hex)
    ensures 0 <= writer_number_value(bytes.take(prefix), hex) <= writer_number_value(bytes, hex)
    decreases bytes.len()
{
    if bytes.len() as int == prefix {
        assert(bytes.take(prefix) =~= bytes);
        if prefix > 0 {
            writer_number_prefix_bound(bytes.drop_last(), prefix - 1, hex);
        }
    } else {
        writer_number_prefix_bound(bytes.drop_last(), prefix, hex);
        writer_number_prefix_bound(bytes.drop_last(), bytes.len() - 1, hex);
        assert(bytes.drop_last().take(prefix) =~= bytes.take(prefix));
    }
    assert(writer_base(hex) == 10 || writer_base(hex) == 16);
    if bytes.len() > 0 {
        assert(writer_digit_value(bytes.last(), hex) is Some);
    }
}

pub open spec fn writer_number_rule(bytes: &[u8], hex: bool, value: Option<u64>) -> bool {
    let numeric = writer_number_value(bytes@, hex);
    &&& (value is Some) <==> (bytes@.len() > 0 && writer_numeric_bytes(bytes@, hex) && numeric <= u64::MAX)
    &&& value matches Some(result) ==> result as int == numeric
}

pub open spec fn writer_component_rule(path: &[u8], start: usize) -> bool {
    &&& start <= path@.len()
    &&& start > 0 ==> path@[start - 1] == b'/'
    &&& forall|at: int| start <= at < path@.len() ==> #[trigger] path@[at] != b'/'
}

}

verus! {

pub open spec fn writer_library_path_rule(path: &[u8], allowed: bool) -> bool {
    let raw = path@;
    let root = matches_at(raw, b"/lib/"@, 0) || matches_at(raw, b"/usr/lib/"@, 0);
    let no_navigation = !response_contains_rule(raw, b"/../"@, true)
        && !response_contains_rule(raw, b"/./"@, true);
    allowed <==> root && no_navigation && exists|start: usize|
        writer_component_rule(path, start) && raw.len() - start > 3
        && (matches_at(raw.skip(start as int), b".so"@, raw.len() - start - 3)
            || response_contains_rule(#[trigger] raw.skip(start as int), b".so."@, true))
}

}

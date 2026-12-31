verus! {
pub open spec fn hex_prefix(bytes: Seq<u8>, end: int) -> bool {
    forall|i: int| 0 <= i < end ==> (48 <= #[trigger] bytes[i] <= 57 || 97 <= bytes[i] <= 102)
}

pub open spec fn is_prefix_to(bytes: Seq<u8>, prefix: Seq<u8>, end: int) -> bool {
    forall|i:int| 0 <= i < end ==> #[trigger] bytes[i] == prefix[i]
}

pub open spec fn is_prefix(bytes: Seq<u8>, prefix: Seq<u8>) -> bool {
    bytes.len() >= prefix.len() && is_prefix_to(bytes, prefix, prefix.len() as int)
}

pub open spec fn id_bytes_result(value: Seq<u8>, prefix: Seq<u8>, result: bool) -> bool {
    result == (value.len() == prefix.len() + 32 && is_prefix(value, prefix) && hex_prefix(value.subrange(prefix.len() as int, value.len() as int), 32))
}

pub open spec fn prefix_result(bytes: Seq<u8>, prefix: Seq<u8>, result: bool) -> bool {
    result == is_prefix(bytes, prefix)
}

pub open spec fn hex_result(bytes: Seq<u8>, width: usize, result: bool) -> bool {
    result == (bytes.len() == width && hex_prefix(bytes, bytes.len() as int))
}
}

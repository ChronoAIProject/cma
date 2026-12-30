verus! {
pub open spec fn service_key_prefix(bytes: Seq<u8>, result: bool) -> bool {
    result == (has_prefix(bytes, seq![b'n', b'y', b'x', b'_'])
        || has_prefix(bytes, seq![b'n', b'y', b'x', b'i', b'd', b'_', b'a', b'g', b'_']))
}

pub open spec fn has_prefix(bytes: Seq<u8>, prefix: Seq<u8>) -> bool {
    bytes.len() >= prefix.len() && (forall |index: int| 0 <= index < prefix.len() ==> #[trigger] bytes[index] == prefix[index])
}
}

verus! {

pub open spec fn image_digest_prefix() -> Seq<u8> {
    seq![b's', b'h', b'a', b'2', b'5', b'6', b':']
}

pub open spec fn image_digest_entry_rule(bytes: Seq<u8>) -> bool {
    &&& bytes.len() == 71
    &&& bytes.take(7) =~= image_digest_prefix()
    &&& forall |i: int| 7 <= i < bytes.len() ==> {
        let byte = #[trigger] bytes[i];
        b'0' <= byte <= b'9' || b'a' <= byte <= b'f'
    }
}

pub open spec fn image_field(bytes: Seq<u8>, start: int, end: int) -> bool {
    &&& 0 <= start <= end <= bytes.len()
    &&& (start == 0 || bytes[start - 1] == b',')
    &&& (end == bytes.len() || bytes[end] == b',')
    &&& forall |i: int| start <= i < end ==> #[trigger] bytes[i] != b','
}

pub open spec fn image_field_matches(bytes: Seq<u8>, check: &FieldMatch<'_>) -> bool {
    match check {
        FieldMatch::Invalid => !image_digest_entry_rule(bytes),
        FieldMatch::Exact(digest) => bytes == digest@,
    }
}

pub open spec fn image_bytes_equal(left: Seq<u8>, right: Seq<u8>) -> bool {
    left == right
}

pub open spec fn contains_image_field_rule(bytes: Seq<u8>, check: &FieldMatch<'_>) -> bool {
    exists |lo: int, hi: int| #[trigger] image_field(bytes, lo, hi)
        && image_field_matches(bytes.subrange(lo, hi), check)
}

pub open spec fn image_digest_suffix_start(bytes: Seq<u8>, start: int) -> bool {
    &&& 0 <= start <= bytes.len()
    &&& (start == 0 || bytes[start - 1] == b'@')
    &&& forall |i: int| start <= i < bytes.len() ==> #[trigger] bytes[i] != b'@'
}

}

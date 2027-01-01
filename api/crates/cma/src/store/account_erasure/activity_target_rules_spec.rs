verus! {

pub open spec fn sandbox_activity_prefix() -> Seq<u8> {
    seq![b's', b'a', b'n', b'd', b'b', b'o', b'x', b':']
}

pub open spec fn sandbox_activity_suffix() -> Seq<u8> {
    seq![b':', b'e', b'v', b'e', b'n', b't', b's']
}

pub open spec fn activity_window_matches(value: Seq<u8>, start: int, window: Seq<u8>, len: int) -> bool {
    forall |i: int| 0 <= i < len ==> value[start + i] == #[trigger] window[i]
}

pub open spec fn activity_id_byte(byte: u8) -> bool {
    b'A' <= byte <= b'Z' || b'a' <= byte <= b'z' || b'0' <= byte <= b'9'
        || byte == b'_' || byte == b'-'
}

pub open spec fn sandbox_activity_end(value: Seq<u8>) -> int {
    let prefix = sandbox_activity_prefix();
    let suffix = sandbox_activity_suffix();
    if value.len() >= prefix.len() + suffix.len()
        && activity_window_matches(value, value.len() - suffix.len(), suffix, suffix.len() as int)
    {
        value.len() - suffix.len()
    } else {
        value.len() as int
    }
}

pub open spec fn erasure_activity_target_rule(
    kind: Option<&str>, value: Seq<u8>, range: Option<(usize, usize)>,
) -> bool {
    let prefix = sandbox_activity_prefix();
    let end = sandbox_activity_end(value);
    let valid_kind = kind matches Some(text) && text@ == "resource"@;
    if valid_kind && prefix.len() < end
        && activity_window_matches(value, 0, prefix, prefix.len() as int)
        && (forall |i: int| prefix.len() <= i < end ==> activity_id_byte(#[trigger] value[i]))
    {
        range == Some((prefix.len() as usize, end as usize))
    } else {
        range.is_none()
    }
}

}

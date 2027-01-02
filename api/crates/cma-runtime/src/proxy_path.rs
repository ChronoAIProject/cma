//! The relative path syntax accepted by the sandbox credential proxies.

#[cfg(verus_keep_ghost)]
include!("proxy_path_spec.rs");

/// A segment may contain ordinary bytes, with or without percent escaping.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures proxy_segment_rule(segment@, result)))]
pub fn unsafe_segment(segment: &[u8]) -> bool {
    let mut decoded = Vec::with_capacity(segment.len());
    decoded.extend_from_slice(segment);
    #[cfg(verus_keep_ghost)]
    proof! { assert(decoded@ =~= segment@); }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant proxy_segment_is_unsafe(segment@) == proxy_segment_is_unsafe(decoded@),
        decreases decoded@.len(),
    ))]
    loop {
        let unsafe_bytes = unsafe_decoded_segment(&decoded);
        if unsafe_bytes {
            #[cfg(verus_keep_ghost)]
            proof! {
                disclose_segment_rule(decoded@);
                assert(proxy_segment_is_unsafe(decoded@));
                assert(proxy_segment_is_unsafe(segment@));
            }
            return true;
        }
        let has_percent = has_percent(&decoded);
        #[cfg(verus_keep_ghost)]
        proof! {
            disclose_segment_rule(decoded@);

        }
        if !has_percent {
            #[cfg(verus_keep_ghost)]
            proof! { assert(!proxy_segment_is_unsafe(segment@)); }
            return false;
        }
        let Some(next) = percent_decode(&decoded) else {
            return true;
        };
        decoded = next;
    }
}

/// Distinguish an ordinary segment from a segment requiring a decoding round.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures percent_present_rule(segment@, result)))]
pub fn has_percent(segment: &[u8]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= segment@.len(), !has_percent_before(segment@, index as int),
        decreases segment@.len() - index,
    ))]
    while index < segment.len() {
        if segment[index] == b'%' {
            return true;
        }
        index += 1;
    }
    false
}

/// Dot segments, path separators and control bytes are forbidden at every decoding round.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures decoded_segment_rule(segment@, result)))]
pub fn unsafe_decoded_segment(segment: &[u8]) -> bool {
    if (segment.len() == 1 && segment[0] == b'.')
        || (segment.len() == 2 && segment[0] == b'.' && segment[1] == b'.')
    {
        return true;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= segment@.len(),
            !dot_segment(segment@),
            forall|i: int| 0 <= i < index ==> !forbidden_segment_byte(#[trigger] segment@[i]),
        decreases segment@.len() - index,
    ))]
    while index < segment.len() {
        if matches!(segment[index], b'/' | b'\\' | 0..=31 | 127) {
            return true;
        }
        index += 1;
    }
    false
}

/// Decode ASCII percent triplets and preserve every unescaped byte in order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures percent_decode_rule(value@, result)))]
pub fn percent_decode(value: &[u8]) -> Option<Vec<u8>> {
    let mut decoded = Vec::with_capacity(value.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= value@.len() <= usize::MAX, decoded@.len() <= index,
            decoded@.len() == index ==> !has_percent_before(value@, index as int),
            decode_progress(value@, index as int, decoded@),
        decreases value@.len() - index,
    ))]
    while index < value.len() {
        #[cfg(verus_keep_ghost)]
        let before: Ghost<usize> = verus_exec_expr!(Ghost(index));
        #[cfg(verus_keep_ghost)]
        let prefix: Ghost<Seq<u8>> = verus_exec_expr!(Ghost(decoded@));
        let byte;
        if value[index] == b'%' {
            if value.len() - index < 3 {
                #[cfg(verus_keep_ghost)]
                proof! { reveal_with_fuel(decode_suffix, 1); }
                return None;
            }
            let high = hex_value(value[index + 1]);
            let low = hex_value(value[index + 2]);
            let (Some(high), Some(low)) = (high, low) else {
                #[cfg(verus_keep_ghost)]
                proof! { reveal_with_fuel(decode_suffix, 1); }
                return None;
            };
            byte = high * 16 + low;
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(hexadecimal_digit(value@[index + 1]) == Some(high));
                assert(hexadecimal_digit(value@[index + 2]) == Some(low));
                assert(percent_unit(value@, index as int) == Some((byte, 3int)));
            }
            index += 3;
        } else {
            byte = value[index];
            index += 1;
        }
        #[cfg(verus_keep_ghost)]
        proof! {
            reveal_with_fuel(decode_suffix, 1);
            assert(decode_progress(value@, before@ as int, prefix@));
            assert(percent_unit(value@, before@ as int) == Some((byte, index as int - before@)));
            match decode_suffix(value@, index as int) {
                Some(tail) => {
                    assert(decode_suffix(value@, before@ as int) == Some(seq![byte] + tail));
                    assert((prefix@ + seq![byte]) + tail =~= prefix@ + (seq![byte] + tail));
                }
                None => assert(decode_suffix(value@, before@ as int).is_none()),
            }
        }
        decoded.push(byte);
        #[cfg(verus_keep_ghost)]
        proof! {
            assert(decoded@ =~= prefix@ + seq![byte]);
            assert(decode_progress(value@, index as int, decoded@));
            if decoded@.len() == index {
                assert forall|i: int| 0 <= i < index implies #[trigger] value@[i] != b'%' by {}
            }
        }
    }
    #[cfg(verus_keep_ghost)]
    proof! {
        reveal_with_fuel(decode_suffix, 1);
        assert(decoded@ + Seq::<u8>::empty() =~= decoded@);
    }
    Some(decoded)
}

/// A percent-escape digit has a value only for the three hexadecimal ranges.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hex_digit_rule(value, result)))]
pub fn hex_value(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

/// An upstream path must start at the root and every complete segment must be safe.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unsafe_path_rule(input.spec_bytes(), result)))]
pub fn unsafe_path(input: &str) -> bool {
    let path = input.as_bytes();
    if path.is_empty() || path[0] != b'/' {
        return true;
    }
    let mut start = 1;
    let mut end = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant path@ == input.spec_bytes(), 1 <= start <= end <= path@.len() <= usize::MAX,
            path@[0] == b'/', path@[start - 1] == b'/',
            forall|i: int| start <= i < end ==> #[trigger] path@[i] != b'/',
            !unsafe_path_before(path@, start as int),
        decreases path@.len() - end,
    ))]
    loop {
        if end == path.len() || path[end] == b'/' {
            let segment = &path[start..end];
            if unsafe_segment(segment) {
                #[cfg(verus_keep_ghost)]
                proof! { assert(unsafe_path_segment(path@, start as int, end as int)); }
                return true;
            }
            if end == path.len() {
                #[cfg(verus_keep_ghost)]
                proof! { path_prefix_extension(path@, start as int, end as int); }
                return false;
            }
            #[cfg(verus_keep_ghost)]
            proof! { path_prefix_extension(path@, start as int, end as int); }
            start = end + 1;
        }
        end += 1;
    }
}

#[cfg(verus_keep_ghost)]
vstd::prelude::verus! {

pub proof fn disclose_segment_rule(segment: Seq<u8>)
    ensures proxy_segment_is_unsafe(segment) == (
        has_forbidden_segment_bytes(segment)
        || (has_percent_before(segment, segment.len() as int) && match decode_suffix(segment, 0) {
            None => true,
            Some(next) => next.len() < segment.len() && proxy_segment_is_unsafe(next),
        })
    ),
{
    reveal_with_fuel(proxy_segment_is_unsafe, 1);
}

pub proof fn path_prefix_extension(path: Seq<u8>, start: int, end: int)
    requires path_segment(path, start, end), !unsafe_path_before(path, start),
        !proxy_segment_is_unsafe(path.subrange(start, end)),
    ensures !unsafe_path_before(path, end + 1),
{
    assert forall|left: int, right: int| left < end + 1 implies !#[trigger] unsafe_path_segment(path, left, right) by {
        if unsafe_path_segment(path, left, right) {
            assert(left >= start);
            if left > start {
                assert(path[left - 1] == b'/');
                assert(path[left - 1] != b'/');
            }
            if right < end {
                assert(path[right] == b'/');
                assert(path[right] != b'/');
            } else if right > end {
                assert(end < path.len());
                assert(path[end] == b'/');
                assert(path[end] != b'/');
            }
        }
    }
}

}

use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
    pub open spec fn dot_segment(value: Seq<u8>) -> bool {
        (value.len() == 1 && value[0] == 46)
            || (value.len() == 2 && value[0] == 46 && value[1] == 46)
    }

    pub open spec fn forbidden_segment_byte(byte: u8) -> bool {
        byte <= 31 || byte == 127 || byte == 47 || byte == 92
    }

    pub open spec fn has_forbidden_segment_bytes(value: Seq<u8>) -> bool {
        dot_segment(value)
            || exists|i: int| 0 <= i < value.len() && forbidden_segment_byte(#[trigger] value[i])
    }

    pub open spec fn decoded_segment_rule(segment: Seq<u8>, result: bool) -> bool {
        result <==> has_forbidden_segment_bytes(segment)
    }

    pub open spec fn has_percent_before(value: Seq<u8>, end: int) -> bool {
        exists|i: int| 0 <= i < end && #[trigger] value[i] == b'%'
    }

    pub open spec fn percent_present_rule(segment: Seq<u8>, result: bool) -> bool {
        result <==> has_percent_before(segment, segment.len() as int)
    }

    pub open spec fn hex_digit_rule(value: u8, result: Option<u8>) -> bool {
        result == match value {
            48..=57 => Some((value - 48) as u8),
            65..=70 => Some((value - 55) as u8),
            97..=102 => Some((value - 87) as u8),
            _ => None,
        }
    }

    pub open spec fn hexadecimal_digit(value: u8) -> Option<u8> {
        if 48 <= value <= 57 {
            Some((value - 48) as u8)
        } else if 65 <= value <= 70 {
            Some((value - 55) as u8)
        } else if 97 <= value <= 102 {
            Some((value - 87) as u8)
        } else {
            None
        }
    }

    pub open spec fn percent_unit(value: Seq<u8>, position: int) -> Option<(u8, int)> {
        if value[position] != b'%' {
            Some((value[position], 1))
        } else if position + 2 < value.len() {
            match (hexadecimal_digit(value[position + 1]), hexadecimal_digit(value[position + 2])) {
                (Some(high), Some(low)) => Some(((high * 16 + low) as u8, 3)),
                _ => None,
            }
        } else {
            None
        }
    }

    #[verifier::opaque]
    pub open spec fn decode_suffix(value: Seq<u8>, position: int) -> Option<Seq<u8>>
        decreases value.len() - position,
    {
        if position >= value.len() {
            Some(Seq::empty())
        } else {
            match percent_unit(value, position) {
                Some((byte, width)) => match decode_suffix(value, position + width) {
                    Some(rest) => Some(seq![byte] + rest),
                    None => None,
                },
                None => None,
            }
        }
    }

    pub open spec fn decode_progress(value: Seq<u8>, position: int, prefix: Seq<u8>) -> bool {
        decode_suffix(value, 0) == match decode_suffix(value, position) {
            Some(remaining) => Some(prefix + remaining),
            None => None,
        }
    }

    pub open spec fn percent_decode_rule(value: Seq<u8>, result: Option<Vec<u8>>) -> bool {
        &&& match result {
            Some(bytes) => decode_suffix(value, 0) == Some(bytes@)
                && bytes@.len() <= value.len()
                && (has_percent_before(value, value.len() as int) ==> bytes@.len() < value.len()),
            None => decode_suffix(value, 0).is_none(),
        }
    }

    #[verifier::opaque]
    pub open spec fn proxy_segment_is_unsafe(segment: Seq<u8>) -> bool
        decreases segment.len(),
    {
        has_forbidden_segment_bytes(segment)
            || (has_percent_before(segment, segment.len() as int) && match decode_suffix(segment, 0) {
                None => true,
                Some(next) => next.len() < segment.len() && proxy_segment_is_unsafe(next),
            })
    }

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

    pub open spec fn proxy_segment_rule(segment: Seq<u8>, result: bool) -> bool {
        result <==> proxy_segment_is_unsafe(segment)
    }
    pub open spec fn path_segment(path: Seq<u8>, start: int, end: int) -> bool {
        &&& 1 <= start <= end <= path.len()
        &&& path[start - 1] == b'/'
        &&& (end == path.len() || path[end] == b'/')
        &&& (forall|i: int| start <= i < end ==> #[trigger] path[i] != b'/')
    }

    pub open spec fn unsafe_path_segment(path: Seq<u8>, start: int, end: int) -> bool {
        path_segment(path, start, end) && proxy_segment_is_unsafe(path.subrange(start, end))
    }

    pub open spec fn unsafe_path_before(path: Seq<u8>, offset: int) -> bool {
        exists|start: int, end: int| start < offset && #[trigger] unsafe_path_segment(path, start, end)
    }

    pub open spec fn unsafe_path_rule(path: Seq<u8>, result: bool) -> bool {
        result <==> path.len() == 0 || path[0] != b'/' || unsafe_path_before(path, path.len() as int + 1)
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

use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn white_space_scalar(value: int) -> bool {
    (0x09 <= value <= 0x0d) || value == 0x20 || value == 0x85 || value == 0xa0
        || value == 0x1680 || (0x2000 <= value <= 0x200a)
        || value == 0x2028 || value == 0x2029 || value == 0x202f
        || value == 0x205f || value == 0x3000
}

pub open spec fn continuation(byte: u8) -> bool {
    128 <= byte <= 191
}

pub open spec fn unicode_space(bytes: Seq<u8>) -> bool {
    if bytes.len() == 1 {
        bytes[0] <= 127 && white_space_scalar(bytes[0] as int)
    } else if bytes.len() == 2 {
        194 <= bytes[0] <= 223 && continuation(bytes[1])
            && white_space_scalar((bytes[0] as int - 192) * 64 + bytes[1] as int - 128)
    } else if bytes.len() == 3 {
        224 <= bytes[0] <= 239 && continuation(bytes[1]) && continuation(bytes[2])
            && white_space_scalar((bytes[0] as int - 224) * 4096
                + (bytes[1] as int - 128) * 64 + bytes[2] as int - 128)
            && (bytes[0] > 224 || bytes[1] >= 160)
    } else {
        false
    }
}

pub open spec fn leading_space(bytes: Seq<u8>, width: usize) -> bool {
    &&& width <= bytes.len()
    &&& width <= 3
    &&& forall |n: int| 1 <= n <= 3 && n <= bytes.len() ==>
        (#[trigger] unicode_space(bytes.take(n)) <==> n == width)
}

pub open spec fn trailing_space(bytes: Seq<u8>, width: usize) -> bool {
    &&& width <= bytes.len()
    &&& if width == 0 {
        forall |n: int| 1 <= n <= 3 && n <= bytes.len() ==>
            !#[trigger] unicode_space(bytes.skip(bytes.len() - n))
    } else {
        1 <= width <= 3 && unicode_space(bytes.skip(bytes.len() - width))
    }
}

pub open spec fn dropped_prefix(bytes: Seq<u8>, end: int) -> bool
    decreases end
{
    end == 0 || (exists |start: int| 0 <= start < end
        && #[trigger] leading_space(bytes.skip(start), (end - start) as usize)
        && dropped_prefix(bytes, start))
}

pub open spec fn dropped_suffix(bytes: Seq<u8>, start: int) -> bool
    decreases bytes.len() - start
{
    start == bytes.len() || (exists |end: int| start < end <= bytes.len()
        && #[trigger] trailing_space(bytes.take(end), (end - start) as usize)
        && dropped_suffix(bytes, end))
}

pub open spec fn trimmed_range(bytes: Seq<u8>, bounds: (usize, usize)) -> bool {
    let (start, end) = bounds;
    &&& start <= end <= bytes.len()
    &&& dropped_prefix(bytes, start as int)
    &&& dropped_suffix(bytes.skip(start as int), end as int - start)
    &&& leading_space(bytes.skip(start as int), 0)
    &&& trailing_space(bytes.skip(start as int).take(end as int - start), 0)
}

pub open spec fn status_value_range(
    status: Seq<u8>, prefix: Seq<u8>, result: Option<(usize, usize)>,
) -> bool {
    match result {
        None => crate::rules::first_status_field_rule(status, prefix, None),
        Some((start, end)) => {
            &&& start <= end <= status.len()
            &&& exists |offset: usize, line_end: usize, low: usize, high: usize| {
                let value_start = offset as int + prefix.len();
                &&& #[trigger] crate::rules::status_field_at(status, prefix, offset as int)
                &&& crate::rules::first_status_field_rule(status, prefix, Some(offset))
                &&& #[trigger] crate::rules::status_line_end_rule(status.skip(offset as int + prefix.len()), line_end)
                &&& #[trigger] trimmed_range(status.skip(offset as int + prefix.len()).take(line_end as int), (low, high))
                &&& start as int == value_start + low
                &&& end as int == value_start + high
            }
        },
    }
}

pub open spec fn rss_range_rule(status: Seq<u8>, result: Option<(usize, usize)>) -> bool {
    status_value_range(status, b"VmRSS:"@, result)
}

pub open spec fn rss_value_rule(status: Seq<u8>, result: Option<&[u8]>) -> bool {
    match result {
        None => rss_range_rule(status, None),
        Some(value) => exists |start: usize, end: usize|
            #[trigger] rss_range_rule(status, Some((start, end)))
                && value@ =~= status.skip(start as int).take(end as int - start),
    }
}

}

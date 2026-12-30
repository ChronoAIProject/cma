verus! {

pub open spec fn range_seconds_rule(range: Range, seconds: u64) -> bool {
    if range.to > range.from {
        range.from as int + seconds == range.to
    } else {
        seconds == 0
    }
}

pub open spec fn range_intersection_rule(range: Range, other: Range, result: Range) -> bool {
    &&& result.from >= range.from && result.from >= other.from
    &&& (result.from == range.from || result.from == other.from)
    &&& result.to >= result.from
    &&& if range.to >= result.from && other.to >= result.from {
        result.to <= range.to && result.to <= other.to
            && (result.to == range.to || result.to == other.to)
    } else {
        result.to == result.from
    }
}

}

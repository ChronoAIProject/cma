verus! {

pub open spec fn available(point: Option<u64>, after: Option<u64>) -> bool {
    match point {
        None => false,
        Some(value) => match after {
            None => true,
            Some(previous) => previous < value,
        },
    }
}

pub open spec fn no_later(value: u64, point: Option<u64>, after: Option<u64>) -> bool {
    match point {
        None => true,
        Some(candidate) => available(point, after) ==> value <= candidate,
    }
}

pub open spec fn transcript_earlier_point_rule(
    left: Option<u64>, right: Option<u64>, after: Option<u64>, result: Option<u64>,
) -> bool {
    match result {
        None => !available(left, after) && !available(right, after),
        Some(value) => {
            &&& available(result, after)
            &&& (result == left || result == right)
            &&& no_later(value, left, after)
            &&& no_later(value, right, after)
        },
    }
}

pub open spec fn transcript_next_point_rule(
    turn: u64, owner: u64, metadata: Option<u64>, ending: Option<u64>, after: u64,
    result: Option<u64>,
) -> bool {
    match result {
        None => turn <= after && owner <= after && !available(metadata, Some(after))
            && !available(ending, Some(after)),
        Some(value) => {
            &&& after < value
            &&& (turn == value || owner == value || metadata == result || ending == result)
            &&& (turn > after ==> value <= turn)
            &&& (owner > after ==> value <= owner)
            &&& no_later(value, metadata, Some(after))
            &&& no_later(value, ending, Some(after))
        },
    }
}

pub open spec fn transcript_header_points_rule(
    turn: u64, owner: u64, metadata: Option<u64>, ending: Option<u64>, result: Seq<u64>,
) -> bool {
    &&& result.len() <= 4
    &&& result.len() >= 1
    &&& original_point(turn, owner, metadata, ending, result[0])
    &&& (result.len() >= 2 ==> result[0] < result[1]
        && original_point(turn, owner, metadata, ending, result[1]))
    &&& (result.len() >= 3 ==> result[1] < result[2]
        && original_point(turn, owner, metadata, ending, result[2]))
    &&& (result.len() >= 4 ==> result[2] < result[3]
        && original_point(turn, owner, metadata, ending, result[3]))
    &&& includes_optional(result, Some(turn))
    &&& includes_optional(result, Some(owner))
    &&& includes_optional(result, metadata)
    &&& includes_optional(result, ending)
}

pub open spec fn original_point(
    turn: u64, owner: u64, metadata: Option<u64>, ending: Option<u64>, point: u64,
) -> bool {
    point == turn || point == owner || metadata == Some(point) || ending == Some(point)
}

pub open spec fn includes_optional(result: Seq<u64>, point: Option<u64>) -> bool {
    match point {
        Some(value) => (result.len() >= 1 && result[0] == value)
            || (result.len() >= 2 && result[1] == value)
            || (result.len() >= 3 && result[2] == value)
            || (result.len() >= 4 && result[3] == value),
        None => true,
    }
}

}

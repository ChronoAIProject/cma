verus! {
pub closed spec fn number(value: Generation) -> u64 {
    value.0
}

pub open spec fn generation_result(value: u64, result: ProtocolResult<Generation>) -> bool {
    if 1 <= value <= 9223372036854775807 {
        result.is_ok() && number(result->Ok_0) == value
    } else {
        result == Err(ProtocolError::InvalidIdentity)
    }
}

pub open spec fn generation_value(value: Generation, result: u64) -> bool {
    result == number(value)
}

pub open spec fn generation_in_domain(value: Generation) -> bool {
    1 <= number(value) <= 9_223_372_036_854_775_807
}

pub open spec fn next_generation(value: Generation, result: ProtocolResult<Generation>) -> bool {
    let next = (number(value) as int) + 1;
    if next <= 9_223_372_036_854_775_807 {
        result.is_ok() && number(result->Ok_0) as int == next
    } else {
        result == Err(ProtocolError::InvalidIdentity)
    }
}
}

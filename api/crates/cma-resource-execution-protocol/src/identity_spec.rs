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

pub open spec fn next_generation(value: Generation, result: ProtocolResult<Generation>) -> bool {
    if number(value) < 9223372036854775807 {
        result.is_ok() && number(result->Ok_0) == number(value) + 1
    } else if number(value) == 18446744073709551615 {
        result == Err(ProtocolError::Capacity)
    } else {
        result == Err(ProtocolError::InvalidIdentity)
    }
}
}

verus! {

pub open spec fn admission_field_rule(name: &str, allowed: bool) -> bool {
    allowed <==> name@ == "grant_id"@ || name@ == "scope_digest"@
        || name@ == "granted_at_ms"@ || name@ == "token_generation"@
}

pub open spec fn admission_time_rule(stored: i64, decoded: Option<u64>) -> bool {
    match decoded {
        Some(value) => value as int == stored as int,
        None => stored < 0,
    }
}

pub open spec fn admission_generation_rule(generation: StoredField<i64>, result: Result<Option<u64>, ()>) -> bool {
    match result {
        Ok(None) => generation is Missing,
        Ok(Some(positive)) => generation matches StoredField::Value(value) && value > 0 && positive as int == value as int,
        Err(_) => match generation {
            StoredField::Invalid => true,
            StoredField::Value(value) => value <= 0,
            StoredField::Missing => false,
        },
    }
}

pub open spec fn admission_numbers_rule(time: u64, generation: Option<u64>, result: Result<(i64, Option<i64>), AdmissionNumberRefusal>) -> bool {
    match result {
        Ok((stored_time, None)) => stored_time as int == time as int && generation is None,
        Ok((stored_time, Some(stored_generation))) => stored_time as int == time as int
            && stored_generation > 0 && (generation matches Some(value) && value as int == stored_generation as int),
        Err(AdmissionNumberRefusal::Admission) => time > i64::MAX as u64 || generation == Some(0),
        Err(AdmissionNumberRefusal::GenerationRange) => time <= i64::MAX as u64
            && (generation matches Some(value) && value > i64::MAX as u64),
    }
}

pub open spec fn admission_ascii_hex(ascii: u8) -> bool {
    48 <= ascii <= 57 || 97 <= ascii <= 102
}

pub open spec fn admission_digit_value(ascii: u8) -> int {
    if 48 <= ascii <= 57 { ascii as int - 48 } else { ascii as int - 87 }
}

pub open spec fn admission_hex_pair(value: u8, high: u8, low: u8) -> bool {
    admission_ascii_hex(high) && admission_ascii_hex(low)
        && admission_digit_value(high) == value as int / 16
        && admission_digit_value(low) == value as int % 16
}

pub open spec fn admission_hex_text(text: Seq<u8>) -> bool {
    forall |j: int| 0 <= j < text.len() ==> admission_ascii_hex(#[trigger] text[j])
}

pub open spec fn admission_encode_hex_rule(value: &[u8], encoded: Vec<u8>) -> bool {
    encoded@.len() == 2 * value@.len() &&
        forall |i: int| 0 <= i < value@.len() ==> admission_hex_pair(#[trigger] value@[i], encoded@[2 * i], encoded@[2 * i + 1])
}

pub open spec fn admission_decode_hex_rule<const N: usize>(text: &[u8], result: Option<[u8; N]>) -> bool {
    match result {
        Some(decoded) => text@.len() == 2 * N &&
            forall |i: int| 0 <= i < N ==> admission_hex_pair(#[trigger] decoded@[i], text@[2 * i], text@[2 * i + 1]),
        None => text@.len() != 2 * N || !admission_hex_text(text@),
    }
}

}

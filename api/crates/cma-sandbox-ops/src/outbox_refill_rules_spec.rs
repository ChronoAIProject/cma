use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn refill_scope_rule(buckets: &[u16], limit: u16, allowed: bool) -> bool {
    allowed <==> buckets@.len() > 0 && limit > 0
}

pub open spec fn refill_uuid_byte(index: int, byte: u8) -> bool {
    if index == 8 || index == 13 || index == 18 || index == 23 {
        byte == 45
    } else {
        48 <= byte <= 57 || 97 <= byte <= 102
    }
}

pub open spec fn refill_creator_uuid_rule(identity: &str, valid: bool) -> bool {
    let bytes = identity.spec_bytes();
    valid <==> (bytes.len() == 36 && forall|i: int| 0 <= i < 36 ==> refill_uuid_byte(i, #[trigger] bytes[i]))
}

pub open spec fn refill_departure_rule(expired: Option<bool>, departed: bool) -> bool {
    departed <==> expired == Some(true)
}

pub open spec fn refill_claim_source_rule<O>(origin: Option<O>, payload: RefillPayload, result: Option<(O, bool, String)>) -> bool {
    match result {
        Some((o, prepared, claim_key)) => origin == Some(o) && payload == RefillPayload::PoolClaim { prepared, claim_key },
        None => origin is None || payload is Other,
    }
}

pub open spec fn refill_prepared_creator_rule(creator: Option<&str>, prepared: bool, check: bool) -> bool {
    check <==> (creator is Some && prepared)
}

pub open spec fn refill_after_activation_rule(remaining: u16, next: Option<u16>) -> bool {
    match next {
        Some(remaining_after) => remaining_after > 0 && remaining_after as int + 1 == remaining as int,
        None => remaining <= 1,
    }
}

}

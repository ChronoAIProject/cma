verus! {

pub open spec fn infrastructure_read_rule(
    record: Option<Option<u64>>, cutoff: u64, result: InfrastructureRead,
) -> bool {
    let fresh = match record {
        Some(Some(observed)) => (cutoff as int) <= observed as int + 90,
        _ => false,
    };
    &&& ((result is Unavailable) <==> record == None)
    &&& ((result is Retain) ==> fresh)
    &&& ((result is Stale) <==> record.is_some() && !fresh)
}

pub open spec fn binary64_payload(raw: u64) -> int {
    (raw as int) % 9223372036854775808
}

pub open spec fn binary64_non_nan(raw: u64) -> bool {
    let payload = binary64_payload(raw);
    let exponent = payload / 4503599627370496;
    exponent < 2047 || payload % 4503599627370496 == 0
}

pub open spec fn option_binary64_equal_rule(
    left: Option<u64>, right: Option<u64>, result: bool,
) -> bool {
    let equal = match (left, right) {
        (None, None) => true,
        (Some(l), Some(r)) => binary64_non_nan(l)
            && binary64_non_nan(r)
            && (l == r || binary64_payload(l) == 0 && binary64_payload(r) == 0),
        _ => false,
    };
    result <==> equal
}

}

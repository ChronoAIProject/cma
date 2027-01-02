verus! {

pub open spec fn cursor_digest_reads_rule<'a>(
    contiguous: u64, validated: u64, head: Option<&'a str>, validated_head: Option<&'a str>,
    result: (Option<(u64, &'a str)>, Option<(u64, &'a str)>),
) -> bool {
    &&& result.0.is_some() == head.is_some()
    &&& result.1.is_some() == validated_head.is_some()
    &&& result.0 matches Some((sequence, digest)) ==> sequence == contiguous && digest@ == head.unwrap()@
    &&& result.1 matches Some((sequence, digest)) ==> sequence == validated && digest@ == validated_head.unwrap()@
}

pub open spec fn check_cursor_digest_rule(
    expected: &str, retained: Option<&str>, result: Result<(), CursorInspectionError>,
) -> bool {
    if retained matches Some(digest) && digest@ == expected@ {
        result == Ok(())
    } else {
        result == Err(CursorInspectionError::Conflict)
    }
}

pub open spec fn delivery_retry_seconds_rule(
    generation: i64, retry_after: Option<u64>, jitter: u8, result: u64,
) -> bool {
    let exponent = if 1 <= generation <= 8 { (generation - 1) as nat } else { 8nat };
    let local = 5 * vstd::arithmetic::power2::pow2(exponent) as int + (jitter as int) % 5;
    let requested = match retry_after { Some(seconds) => seconds as int, None => 0 };
    &&& result <= 3600
    &&& requested >= 3600 ==> result == 3600
    &&& requested < 3600 ==> result as int == if local >= requested { local } else { requested }
}

}

verus! {

pub open spec fn retry_stem_rule(prefix: &[u8], end: usize) -> bool {
    &&& end <= prefix.len()
    &&& end > 0 ==> prefix@[end as int - 1] != b'/'
    &&& forall|i: int| end <= i < prefix.len() ==> #[trigger] prefix@[i] == b'/'
}

pub open spec fn signed_minute_rule(minute: u64, stored: Option<i64>) -> bool {
    match stored {
        Some(signed) => signed as int == minute as int,
        None => minute > i64::MAX,
    }
}

pub open spec fn decoded_minute_rule(stored: Option<i64>, minute: Option<u64>) -> bool {
    match minute {
        Some(decoded) => stored is Some && stored.unwrap() as int == decoded as int,
        None => stored is None || stored.unwrap() < 0,
    }
}

pub open spec fn retry_due_rule(now: i64, delay: i64, result: (i64, bool)) -> bool {
    let due = now as int + delay as int * 1000;
    &&& result.1 <==> due > i64::MAX as int
    &&& (!result.1 ==> result.0 as int == due)
    &&& (result.1 ==> result.0 as int + 18446744073709551616 == due)
}

}

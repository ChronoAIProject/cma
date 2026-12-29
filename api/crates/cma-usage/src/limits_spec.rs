verus! {

pub open spec fn count_admits_rule(
    limit: CountLimit, current: u32, additional: u32, result: bool,
) -> bool {
    result <==> match limit.0 {
        None => true,
        Some(maximum) => current as int + additional <= maximum,
    }
}

pub open spec fn count_limit_rule(maximum: Option<u32>, result: Option<CountLimit>) -> bool {
    result == if maximum == Some(0) { None } else { Some(CountLimit(maximum)) }
}

}

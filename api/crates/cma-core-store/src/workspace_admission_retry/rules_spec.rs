verus! {

pub open spec fn admission_retry_delay_rule(attempt: usize, result: Option<u64>) -> bool {
    let doubling = seq![1u64, 2u64, 4u64, 8u64, 16u64];
    &&& (result is None <==> attempt == 0)
    &&& (1 <= attempt < 6 ==> result == Some(doubling[attempt as int - 1]))
    &&& (attempt >= 6 ==> result == Some(32u64))
}

pub open spec fn admission_retry_detail_rule(last: Option<&str>, result: &str) -> bool {
    match last {
        Some(detail) => result@ == detail@,
        None => result@ == "no driver result"@,
    }
}

}

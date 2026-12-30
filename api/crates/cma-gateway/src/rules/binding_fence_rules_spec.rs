verus! {

pub open spec fn binding_page_limit_rule(limit: u16, result: Result<i64, &'static str>) -> bool {
    let positive_bounded = 1 <= limit <= 200;
    match result {
        Ok(page) => positive_bounded && page as int == limit as int,
        Err(reason) => !positive_bounded && reason@ == "binding page limit must be between 1 and 200"@,
    }
}

pub open spec fn binding_fence_match_rule(matched: u64, result: bool) -> bool {
    !result == (matched == 0 || matched > 1)
}

}

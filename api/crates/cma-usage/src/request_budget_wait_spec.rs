verus! {

pub open spec fn request_budget_wait_rule(wait_ms: i64, result: Option<u64>) -> bool {
    if wait_ms <= 0 {
        result is None
    } else {
        match result {
            Some(seconds) => seconds as int == 1 + (wait_ms as int - 1) / 1000,
            None => false,
        }
    }
}

}

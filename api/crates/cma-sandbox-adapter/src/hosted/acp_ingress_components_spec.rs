verus! {

pub open spec fn conversation_pool_storage_rule(pool_bytes: usize, result: Option<usize>) -> bool {
    let total = 6 * (pool_bytes as int);
    match result {
        Some(bytes) => bytes as int == total && total <= u32::MAX as int,
        None => total > u32::MAX as int,
    }
}

pub open spec fn conversation_pool_allowance_rule(available: usize, required: usize, result: bool) -> bool {
    result == (available >= required)
}

}

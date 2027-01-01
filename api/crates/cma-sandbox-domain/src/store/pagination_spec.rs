use crate::store::runtime_activity::order::activity_order_rule;

verus! {

pub open spec fn store_page_limit_rule(limit: u16, result: Result<usize, SandboxStoreError>) -> bool {
    &&& (result == Ok(limit as usize) <==> 1 <= limit <= 200)
    &&& (result == Err(SandboxStoreError::InvalidPage) <==> limit == 0 || limit > 200)
}

pub open spec fn store_page_selection_rule(
    rows: usize, limit: usize, result: (usize, Option<usize>),
) -> bool {
    let (len, cursor) = result;
    &&& len <= rows && len <= limit
    &&& (len == rows || len == limit)
    &&& (cursor is Some <==> 0 < len < rows)
    &&& cursor is Some ==> cursor->0 as int + 1 == len as int
}

pub open spec fn store_page_after_rule(key: &[u8], cursor: Option<&[u8]>, result: bool) -> bool {
    &&& cursor is None ==> result
    &&& cursor is Some ==> activity_order_rule(cursor->0, key, result)
}

}

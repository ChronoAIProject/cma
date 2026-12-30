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

}

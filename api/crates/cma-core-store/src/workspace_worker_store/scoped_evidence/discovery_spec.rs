verus! {

pub open spec fn scoped_workspace_page<Key>(
    scope: &WorkScope, after: Option<&ScopedCursor<Key>>, limit: u16, result: Page,
) -> bool {
    let current_cursor = match after {
        Some(cursor) => cursor.placement_revision == scope.placement_revision,
        None => true,
    };
    let valid = 1 <= limit as u32 <= MAX_PAGE_SIZE && current_cursor;
    let current_protocol = scope.protocol == PROTOCOL_VERSION;
    if !valid {
        result is Invalid
    } else if !current_protocol {
        result is Conflict
    } else if scope.buckets@.len() == 0 {
        result is Empty
    } else {
        result is Read
    }
}

}

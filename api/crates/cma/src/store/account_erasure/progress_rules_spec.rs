verus! {

pub open spec fn account_cursor_scope_rule(
    saved: CursorScope<'_>, current: CursorScope<'_>, contexts_match: Option<bool>,
    subjects_match: bool, operation: usize, operations: usize, reuse: bool,
) -> bool {
    !reuse <==> (contexts_match == Some(false)
        || !subjects_match
        || saved.catalog_digest@ != current.catalog_digest@
        || saved.billing_enabled != current.billing_enabled
        || (match (saved.collection, current.collection) {
            (Some(previous), Some(next)) => previous@ != next@,
            (None, None) => false,
            _ => true,
        })
        || saved.indexed != current.indexed
        || operation > operations)
}

}

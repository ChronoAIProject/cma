use crate::provenance_backfill_rules::provenance_cursor_order_rule;

verus! {

pub open spec fn connection_row_in_scope(row: &ConnectionPageRow<'_>) -> bool {
    (row.scoped, row.observed_sandbox@) == (true, row.routed_sandbox@)
}

pub open spec fn connection_page_rule(
    rows: Seq<ConnectionPageRow<'_>>, limit: u16, revision: u64,
    previous: Option<&[u8]>, next: Option<(u64, &[u8])>, admitted: bool,
) -> bool {
    let scope = rows.len() <= limit && forall|i: int| 0 <= i < rows.len() ==>
        #[trigger] connection_row_in_scope(&rows[i]);
    let continuation = match next {
        None => true,
        Some((seen_revision, key)) => seen_revision == revision
            && (previous is None || provenance_cursor_order_rule(previous.unwrap(), key, true)),
    };
    admitted <==> scope && continuation
}

}

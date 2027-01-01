verus! {
    pub open spec fn page_rows_rule(limit: u16, rows: usize, page: PageRows) -> bool {
        match page {
            PageRows::Complete => rows as int <= limit as int,
            PageRows::EndsAt(last) => rows as int == limit as int + 1 && last as int == limit as int - 1,
            PageRows::TooMany => rows as int > limit as int + 1 || (limit == 0 && rows == 1),
        }
    }

    pub open spec fn id_precedes(earlier: &str, later: &str) -> bool {
        crate::agent_access_requests::collections::byte_order_matches(
            vstd::utf8::encode_utf8(earlier@), vstd::utf8::encode_utf8(later@), true)
    }

    pub open spec fn page_row_rule(ended: bool, previous: Option<&str>, id: &str, next: bool) -> bool {
        next <==> !ended
            && (previous is None || id_precedes(previous->Some_0, id))
    }
}

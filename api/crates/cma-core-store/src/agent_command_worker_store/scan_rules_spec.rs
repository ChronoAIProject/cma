verus! {
    pub open spec fn text_precedes(earlier: &str, later: &str) -> bool {
        crate::agent_access_requests::collections::byte_order_matches(
            vstd::utf8::encode_utf8(earlier@), vstd::utf8::encode_utf8(later@), true)
    }

    pub open spec fn scan_cursor_rule(cursor: Option<&str>, last: Option<&str>, next: Option<&str>, forward: bool) -> bool {
        forward <==> (next is Some ==> {
            &&& text_precedes(if cursor is Some { cursor->Some_0 } else { "" }, next->Some_0)
            &&& last is Some ==> !text_precedes(next->Some_0, last->Some_0)
        })
    }

    pub open spec fn listed_page_rule(limit: u16, rows: usize, last: Option<&str>, next: Option<&str>, exact: bool) -> bool {
        exact <==> {
            &&& rows as int <= limit as int
            &&& next is Some ==> rows as int == limit as int && last is Some && last->Some_0@ == next->Some_0@
        }
    }

    pub open spec fn scan_frontier_rule(first: Option<&str>, second: Option<&str>, frontier: Frontier) -> bool {
        let second_behind = second is Some && (first is None || text_precedes(second->Some_0, first->Some_0));
        match frontier {
            Frontier::Open => first is None && second is None,
            Frontier::First => first is Some && !second_behind,
            Frontier::Second => second_behind,
        }
    }

    pub open spec fn inside_frontier_rule(id: &str, frontier: Option<&str>, inside: bool) -> bool {
        inside <==> (frontier is Some ==> !text_precedes(frontier->Some_0, id))
    }
}

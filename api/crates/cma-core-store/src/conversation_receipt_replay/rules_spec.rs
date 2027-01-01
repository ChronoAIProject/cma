verus! {
    pub open spec fn receipt_tail_rule(
        head: u64, tail: Option<u64>, observed_count: usize, receipt_count: usize,
    ) -> bool {
        tail.is_some() && tail.unwrap() == head && observed_count == receipt_count
    }

    pub open spec fn receipt_scan_rule(sequence: u64, first: u64) -> bool {
        first <= sequence
    }

    pub open spec fn receipt_row_rule(row: ReceiptRow, result: ReceiptState) -> bool {
        match result {
            ReceiptState::Exact => row.observed == row.expected && row.content_matches,
            ReceiptState::Missing => row.observed != row.expected,
            ReceiptState::Conflicting => row.observed == row.expected && !row.content_matches,
        }
    }

    pub open spec fn receipt_progress_rule(prior: ReceiptState, row: ReceiptRow, result: ReceiptState) -> bool {
        if prior == ReceiptState::Exact {
            receipt_row_rule(row, result)
        } else {
            result == prior
        }
    }

    pub open spec fn receipt_agent_query_rule(agent: &str, query: (&str, &str)) -> bool {
        query.0@ == "_id"@ && query.1@ == agent@
    }

    pub open spec fn receipt_agent_holds_rule(segmented: bool, same: bool, holds: bool) -> bool {
        holds == (segmented || same)
    }

    pub open spec fn receipt_command_holds_rule(stored: Option<bool>, holds: bool) -> bool {
        holds == (stored == Some(true))
    }

    pub open spec fn receipt_record_holds_rule(same_agent: bool, same_rows: bool, holds: bool) -> bool {
        holds == (same_agent && same_rows)
    }
}

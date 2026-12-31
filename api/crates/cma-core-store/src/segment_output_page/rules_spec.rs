verus! {
    pub open spec fn output_page_rule(from: u64, limit: u16, maximum: u16, changes: u64, result: OutputPage) -> bool {
        let admitted = 0 < limit <= maximum && from <= changes;
        match result {
            OutputPage::Invalid => !admitted,
            OutputPage::Empty => admitted && from == changes,
            OutputPage::Read { end, expected } => admitted && 0 < expected
                && end as int == from as int + expected as int && end <= changes
                && expected as int <= limit as int && (end == changes || expected as int == limit as int),
        }
    }

    pub open spec fn output_cursor_rule(
        from: u64, limit: u16, maximum: u16, changes: u64, result: OutputCursor,
    ) -> bool {
        match result {
            OutputCursor::Invalid => output_page_rule(from, limit, maximum, changes, OutputPage::Invalid),
            OutputCursor::Empty => output_page_rule(from, limit, maximum, changes, OutputPage::Empty),
            OutputCursor::Read(plan) => {
                let interval = OutputPage::Read { end: plan.end, expected: plan.expected };
                output_page_rule(from, limit, maximum, changes, interval)
                    && plan.first == from as i64 && plan.exclusive == plan.end as i64
                    && plan.row_limit as int == plan.expected as int + 1
                    && plan.batch_size as int == limit as int + 1
            },
        }
    }

    pub open spec fn output_row_budget_rule(
        bytes: usize, added: usize, rows: u64, expected: u64, byte_limit: usize, result: Option<usize>,
    ) -> bool {
        let total = bytes as int + added as int;
        match result {
            Some(value) => rows < expected && value as int == total && value <= byte_limit,
            None => rows >= expected || total > byte_limit as int,
        }
    }

    pub open spec fn output_row_identity_rule(
        ordinal: u64, expected: u64, turn: u64, expected_turn: u64, sequence: u64, through: u64,
    ) -> bool {
        ! (ordinal != expected || turn != expected_turn || through < sequence)
    }

    pub open spec fn output_page_complete_rule(
        rows: u64, expected: u64, adjacent: bool, start: Option<bool>, end: Option<bool>,
    ) -> bool {
        rows == expected && adjacent
            && (start.is_some() ==> start.unwrap()) && (end.is_some() ==> end.unwrap())
    }

    pub open spec fn output_totals_equal(actual: Option<OutputTotals>, required: OutputTotals) -> bool {
        match actual {
            Some(counters) => counters@ =~= required@,
            None => false,
        }
    }

    pub open spec fn output_totals_match_rule(actual: Option<OutputTotals>, required: OutputTotals, result: bool) -> bool {
        result == output_totals_equal(actual, required)
    }

    pub open spec fn output_page_bookends_rule(
        from: u64, end: u64, changes: u64,
        first: Option<OutputTotals>, last: Option<OutputTotals>, captured: OutputTotals,
        result: (Option<bool>, Option<bool>),
    ) -> bool {
        &&& result.0.is_some() == (from == 0)
        &&& result.1.is_some() == (end == changes)
        &&& (from == 0 ==> result.0.unwrap() == output_totals_equal(first, [0u64, 0, 0, 0, 0, 0, 0, 0]))
        &&& (end == changes ==> result.1.unwrap() == output_totals_equal(last, captured))
    }

    pub open spec fn output_observed_page_rule(
        observed: Seq<OutputTransition>, expected: u64, from: u64, end: u64, changes: u64,
        captured: OutputTotals, result: bool,
    ) -> bool {
        let complete = observed.len() == expected
            && (from == 0 ==> (0 < observed.len() && observed[0].before@ =~= seq![0u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0u64]))
            && (end == changes ==> (0 < observed.len() && observed.last().after@ =~= captured@));
        let connected = forall|i: int| 0 < i < observed.len() ==>
            (#[trigger] observed[i]).before@ =~= observed[i - 1].after@;
        result <==> complete && connected
    }

    pub open spec fn output_row_rule(
        from: u64, bytes: usize, added: usize, rows: u64, expected: u64, byte_limit: usize, row: Option<OutputRow>,
    ) -> bool {
        let fits = rows < expected && bytes + added <= byte_limit && from + rows <= u64::MAX;
        &&& (row is Some) == fits
        &&& (row is Some ==> row->0.bytes == bytes + added && row->0.ordinal == from + rows)
    }
}

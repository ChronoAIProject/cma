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
}

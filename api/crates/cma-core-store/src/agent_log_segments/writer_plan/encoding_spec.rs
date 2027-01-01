verus! {
    pub open spec fn writer_row_identity(
        writer: &str,
        agent: &str,
        last: i64,
        offset: usize,
        sequence: u64,
        created: bool,
        accepted: bool,
    ) -> bool {
        let addressed = last as int + offset as int + 1;
        let position_matches = offset < 64 && 0 <= addressed <= 9_007_199_254_740_991
            && sequence as int == addressed && created == (addressed == 1);
        accepted == (writer@ == agent@ && position_matches)
    }

    pub open spec fn writer_encoded_total(prior: i64, row_bytes: usize, result: Option<i64>) -> bool {
        let total = prior as int + row_bytes as int;
        let fits = row_bytes <= 16_777_216 && total <= 69_206_016;
        match result {
            Some(recorded) => fits && recorded as int == total,
            None => !fits,
        }
    }
}

verus! {
    pub open spec fn suffix_admission_rule<T>(
        enabled: bool, original_turn: Option<u64>, retained: Option<(&str, u64, T)>,
        through: u64, agent: &str, head: u64, result: SuffixAdmission<T>,
    ) -> bool {
        let inspect = enabled && original_turn.is_some() && retained.is_some();
        let valid = inspect && 0 < original_turn.unwrap() <= retained.unwrap().1
            && retained.unwrap().1 <= through < head && retained.unwrap().0@ == agent@;
        match result {
            SuffixAdmission::Skip => !inspect,
            SuffixAdmission::Conflict => inspect && !valid,
            SuffixAdmission::Extend { turn, after, tail } => valid
                && original_turn == Some(turn) && tail == retained.unwrap().2
                && after as int + 1 == retained.unwrap().1 as int,
        }
    }

    pub open spec fn suffix_range_rule(
        turn: u64, tail: u64, tail_starts_turn: bool, head: u64, distance: u64, result: SuffixRange,
    ) -> bool {
        let is_closed = tail_starts_turn && turn < tail;
        let budget = turn as int + distance as int;
        match result {
            SuffixRange::Closed(bound) => is_closed && bound == tail,
            SuffixRange::Lookup(bound) => !is_closed && tail <= bound <= head
                && bound as int <= budget && (bound == head || bound as int == budget),
            SuffixRange::Fallback => !is_closed && (tail > head || tail as int > budget),
        }
    }

    pub open spec fn suffix_boundary_rule(
        next: Option<u64>, bound: u64, head: u64, result: Option<u64>,
    ) -> bool {
        match result {
            Some(through) => next == Some(through) || (next.is_none() && through == bound && bound == head),
            None => next.is_none() && bound != head,
        }
    }

    pub open spec fn suffix_budget_rule(rows: usize, bytes: usize, row_limit: usize, byte_limit: usize) -> bool {
        !(row_limit < rows || byte_limit < bytes)
    }
}

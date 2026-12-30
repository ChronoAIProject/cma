verus! {
    pub open spec fn review_eligible_rule(terminal: bool, dispatched: bool, marked: bool, result: bool) -> bool {
        result == ((terminal, dispatched, marked) == (false, true, true))
    }

    pub open spec fn review_operation_rule(parked: Option<i64>, dispatched: Option<u64>, result: bool) -> bool {
        let same = parked.is_some() && dispatched.is_some()
            && parked.unwrap() as int == dispatched.unwrap() as int;
        result == same
    }

    pub open spec fn review_resume_rule(scanned: usize, limit: usize, last: Option<u64>, result: Option<u64>) -> bool {
        match result {
            Some(order) => limit < scanned && last == Some(order),
            None => limit >= scanned || last.is_none(),
        }
    }

    pub open spec fn review_window_rule(rows: usize, limit: usize, result: usize) -> bool {
        result <= rows && result <= limit && (result == rows || result == limit)
    }
}

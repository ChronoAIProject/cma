verus! {
pub open spec fn scheduler_retry_admission_rule(retained: Option<u64>, candidate: u64, count: usize, result: bool) -> bool {
    result == (retained.is_some() && retained.unwrap() < candidate
        || retained.is_none() && count != MAX_RETAINED)
}

pub open spec fn scheduler_retry_delay_rule(first: u8, result: u64) -> bool {
    100 <= result <= 250 && (first as int - (result as int - 100)) % 151 == 0
}

pub open spec fn scheduler_retry_reap_rule(retained: Option<(u64, bool)>, confirmed: u64, result: bool) -> bool {
    result == (retained.is_some() && retained.unwrap().0 == confirmed && !retained.unwrap().1)
}

pub open spec fn scheduler_retry_due_rule(pending: bool, before_deadline: bool, result: bool) -> bool {
    !result == (!pending || before_deadline)
}

pub open spec fn scheduler_retry_reap_start_rule(reaping: bool, entries: usize, before_reap: bool, result: bool) -> bool {
    !result == (reaping || entries < 1024 || before_reap)
}

pub open spec fn scheduler_retry_reap_prefix(rows: Seq<(bool, bool)>, end: int) -> Seq<usize>
    decreases end,
{
    if end <= 0 {
        Seq::empty()
    } else {
        let previous = scheduler_retry_reap_prefix(rows, end - 1);
        let (pending, in_flight) = rows[end - 1];
        if !pending && !in_flight && previous.len() < 16 {
            previous.push((end - 1) as usize)
        } else {
            previous
        }
    }
}

pub open spec fn scheduler_retry_reap_selection_rule(rows: &[(bool, bool)], result: &Vec<usize>) -> bool {
    result@ == scheduler_retry_reap_prefix(rows@, rows@.len() as int)
}
}

verus! {

pub open spec fn activity_row_rule(stored: Option<i64>, head: i64, result: bool) -> bool {
    result <==> stored == Some(head)
}

pub open spec fn evidence_row_rule(rows: usize, document: bool, result: EvidenceRow) -> bool {
    match result {
        EvidenceRow::Absent => rows == 0,
        EvidenceRow::One => rows == 1 && document,
        EvidenceRow::Refused => rows > 1 || (rows == 1 && !document),
    }
}

pub open spec fn active_start_rule(row: (&str, u64, Option<u64>), agent: (&str, u64, u64), result: bool) -> bool {
    result <==> {
        &&& row.0@ == agent.0@
        &&& row.1 <= agent.1
        &&& row.2 == Some(agent.2)
    }
}

pub open spec fn activity_evidence_rule<T>(
    activity: Option<Option<T>>, gap: Option<Option<T>>, start: Option<Option<T>>,
    result: Option<(T, Option<T>, Option<T>)>,
) -> bool {
    match result {
        Some(found) => activity == Some(Some(found.0)) && gap == Some(found.1) && start == Some(found.2),
        None => !(activity is Some && activity->0 is Some && gap is Some && start is Some),
    }
}

}

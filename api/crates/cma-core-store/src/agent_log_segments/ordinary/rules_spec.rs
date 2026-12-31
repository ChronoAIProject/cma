verus! {

pub open spec fn ordinary_point_rule(sequence: u64, last: u64, range: Option<(u64, u64)>) -> bool {
    match range {
        Some((after, through)) => 0 < sequence <= last && after == sequence - 1 && through == sequence,
        None => sequence == 0 || sequence > last,
    }
}

pub open spec fn ordinary_answer_rule(
    turn: u64, start: Option<u64>, text: Option<&[u8]>, end: Option<u64>, proved: bool,
) -> bool {
    proved == (start == Some(turn) && end == Some(turn) && (text matches Some(text) && text@.len() > 0))
}

pub open spec fn ordinary_approval_rule(
    stored: &StoredApproval<'_>, requested: &str, epoch: u64, active: Option<u64>, point: ApprovalPoint,
) -> bool {
    let known = stored.id@ == requested@ && stored.epoch <= epoch;
    let current = stored.epoch == epoch && stored.request is Some;
    match point {
        ApprovalPoint::Read(request) => known && current && stored.request == Some(request) && stored.turn == active,
        ApprovalPoint::Absent => known && !current,
        ApprovalPoint::Corrupt => !known || current && stored.turn != active,
    }
}

pub open spec fn ordinary_title_points_rule(turn: u64, facts: &TitleFacts, points: TitlePoints) -> bool {
    let complete = facts.eligible && facts.completed
        && facts.owner is Some && facts.answer is Some && facts.end is Some;
    match points {
        TitlePoints::Read(rows) => facts.turn == turn && complete && rows@ == seq![
            turn, facts.owner.unwrap(), facts.answer.unwrap(), facts.end.unwrap(),
        ],
        TitlePoints::Absent => facts.turn == turn && !complete,
        TitlePoints::Corrupt => facts.turn != turn,
    }
}

pub open spec fn ordinary_title_rows_rule(
    expected: Start<'_>, start: Option<Start<'_>>, texts: (Option<&str>, Option<&str>), end: Option<u64>, proved: bool,
) -> bool {
    proved == (texts.0 is Some && texts.1 is Some && end == Some(expected.sequence)
        && (start matches Some(start)
            && crate::agent_log_segments::transcript_materialize::header::transcript_start_matches_rule(expected, start, true)))
}

}

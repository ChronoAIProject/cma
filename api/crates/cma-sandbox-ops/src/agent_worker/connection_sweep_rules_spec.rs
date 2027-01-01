verus! {

pub open spec fn connection_stall_count(stalls: StalledAdmissions) -> nat {
    match stalls {
        StalledAdmissions::Initial => 0,
        StalledAdmissions::One => 1,
        StalledAdmissions::Two => 2,
    }
}

pub open spec fn connection_slice_start_rule<Key>(
    cursor: Option<Key>,
    stalls: StalledAdmissions,
    start: ConnectionSliceStart<Key>,
) -> bool {
    let previous = connection_stall_count(stalls);
    &&& (start.rewound <==> previous == 2)
    &&& start.cursor == if previous == 2 { None } else { cursor }
    &&& connection_stall_count(start.stalls) == if previous == 2 {
        0
    } else if cursor is Some {
        previous + 1
    } else {
        previous
    }
}

pub open spec fn connection_visit_cursor_rule(
    agent: &str, promoted: bool, resumable: bool, cursor: Option<&str>,
) -> bool {
    (cursor == Some(agent) <==> resumable && !promoted)
        && (cursor is None <==> !resumable || promoted)
}

pub open spec fn connection_slice_budget_rule(
    remaining: usize, timing: Option<(u128, u128)>, yield_now: bool,
) -> bool {
    yield_now <==> remaining > 0 && match timing {
        Some((elapsed, admitted)) => admitted <= elapsed,
        None => false,
    }
}

}

use crate::receiver_renewal::renewal_pod_rule;

verus! {

pub open spec fn ordinary_session_reserve_rule(total: usize, live: usize, ordinary: usize, limit: usize, route: ReserveAdmission) -> bool {
    let wait_at_live_limit = live >= limit && total > live && ordinary < limit;
    match route {
        ReserveAdmission::Available => live < limit && total < limit,
        ReserveAdmission::WaitExiting => wait_at_live_limit || (live < limit && total >= limit),
        ReserveAdmission::Refused => live >= limit && !wait_at_live_limit,
    }
}

pub open spec fn ephemeral_session_admission_rule(busy: usize, allocated: usize, class_limit: usize, physical_limit: usize, route: EphemeralAdmission) -> bool {
    match route {
        EphemeralAdmission::Acquire => busy < class_limit && allocated < physical_limit,
        EphemeralAdmission::NeedEvict => busy < class_limit && allocated >= physical_limit,
        EphemeralAdmission::Wait => busy >= class_limit,
    }
}

pub open spec fn pooled_mark_closing_rule(previous: ClosingState, next: Option<ClosingState>) -> bool {
    next == if previous is Active { Some(ClosingState::Closing) } else { None }
}

pub open spec fn pooled_finish_teardown_rule(previous: ClosingState, transition: (ClosingState, bool)) -> bool {
    transition.0 is Finished && transition.1 == (previous is Closing)
}


pub open spec fn busy_prefix(observations: Seq<SessionObservation>, exclude: Option<u64>, length: int) -> (int, int, int)
    recommends 0 <= length <= observations.len(),
    decreases length,
{
    if length <= 0 {
        (0, 0, 0)
    } else {
        let previous = busy_prefix(observations, exclude, length - 1);
        let row = observations[length - 1];
        let busy = exclude != Some(row.id) && row.busy;
        let live = busy && !row.exiting;
        (previous.0 + if busy { 1int } else { 0int },
            previous.1 + if live { 1int } else { 0int },
            previous.2 + if live && row.ordinary { 1int } else { 0int })
    }
}

pub open spec fn session_busy_counts_rule(observations: Seq<SessionObservation>, exclude: Option<u64>, counts: (usize, usize, usize)) -> bool {
    (counts.0 as int, counts.1 as int, counts.2 as int) == busy_prefix(observations, exclude, observations.len() as int)
}


pub open spec fn session_replacement(row: RenewalPod, expected: RenewalPod) -> bool {
    row.handle@ == expected.handle@ && !renewal_pod_rule(row, expected)
}

pub open spec fn native_session_replaces_rule(rows: Seq<RenewalPod>, expected: RenewalPod, replaces: bool) -> bool {
    replaces <==> exists |i: int| 0 <= i < rows.len() && session_replacement(#[trigger] rows[i], expected)
}

pub open spec fn native_session_contains_rule(rows: Seq<RenewalPod>, expected: RenewalPod, found: bool) -> bool {
    found <==> exists |i: int| 0 <= i < rows.len() && renewal_pod_rule(#[trigger] rows[i], expected)
}

pub open spec fn session_compatible(row: RenewalPod, captured: Seq<RenewalPod>, current: RenewalPod) -> bool {
    row.handle@ != current.handle@ || renewal_pod_rule(row, current) || native_session_contains_rule(captured, row, true)
}

pub open spec fn native_session_compatible_rule(rows: Seq<RenewalPod>, captured: Seq<RenewalPod>, current: RenewalPod, compatible: bool) -> bool {
    compatible <==> forall |i: int| 0 <= i < rows.len() ==> session_compatible(#[trigger] rows[i], captured, current)
}


pub open spec fn idle_sibling_admission_rule(row: IdleSiblingObservation, admitted: bool) -> bool {
    admitted <==> row.same_runtime
        && row.can_borrow == Some(true)
        && row.same_identity == Some(true)
        && row.same_binding == Some(true)
        && row.reusable == Some(true)
        && row.idle == Some(true)
        && row.live_connection == Some(true)
}

}

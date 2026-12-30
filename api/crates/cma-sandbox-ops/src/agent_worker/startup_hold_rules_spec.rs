verus! {

pub open spec fn hold_wake_deadline_rule(
    deadlines: ProbeDeadlines, result: Option<ProbeDeadline>,
) -> bool {
    match deadlines {
        ProbeDeadlines::Resuming => result.is_none(),
        ProbeDeadlines::Closed { permit, probe, reselect, search } =>
            if permit.is_some() {
                result.is_none()
            } else {
                match result {
                    Some(ProbeDeadline::Search) => search >= probe && search >= reselect,
                    Some(ProbeDeadline::Reselect) => reselect >= probe && reselect > search,
                    Some(ProbeDeadline::Probe) => probe > reselect && probe > search,
                    None => false,
                }
            },
    }
}

pub open spec fn closed_count(closed: Seq<bool>, length: nat) -> nat
    decreases length,
{
    if length == 0 || length > closed.len() {
        0
    } else {
        closed_count(closed, (length - 1) as nat) + if closed[length - 1] { 1nat } else { 0nat }
    }
}

pub open spec fn count_closed_holds_rule(closed: Seq<bool>, count: usize) -> bool {
    count <= closed.len() && count as nat == closed_count(closed, closed.len())
}

pub open spec fn excluded_hold_prefix(closed: Seq<bool>, prefix: int, selected: Seq<usize>) -> bool {
    &&& forall|position: int| 0 <= position < selected.len() ==>
        (0 <= #[trigger] selected[position] < prefix && closed[selected[position] as int])
    &&& forall|i: usize| (i as int) < prefix ==> (#[trigger] selected.contains(i) <==> closed[i as int])
}

pub open spec fn closed_hold_exclusions_rule(closed: Seq<bool>, selected: Seq<usize>) -> bool {
    excluded_hold_prefix(closed, closed.len() as int, selected)
}

pub open spec fn deadline_eligible(
    deadlines: Seq<Option<i128>>, index: int, not_after: Option<i128>, after: Option<(i128, usize)>,
) -> bool {
    &&& 0 <= index < deadlines.len()
    &&& deadlines[index].is_some()
    &&& (not_after.is_some() ==> deadlines[index].unwrap() <= not_after.unwrap())
    &&& (after.is_some() ==> {
        let key = after.unwrap();
        deadlines[index].unwrap() > key.0 || (deadlines[index].unwrap() == key.0 && index > key.1)
    })
}

pub open spec fn deadline_precedes(
    deadlines: Seq<Option<i128>>, left: int, right: int,
) -> bool {
    deadlines[left].unwrap() < deadlines[right].unwrap()
        || (deadlines[left] == deadlines[right] && left <= right)
}

pub open spec fn prefix_hold_deadline(
    deadlines: Seq<Option<i128>>, prefix: int, not_after: Option<i128>,
    after: Option<(i128, usize)>, result: Option<usize>,
) -> bool {
    match result {
        None => forall|i: int| 0 <= i < prefix ==>
            !#[trigger] deadline_eligible(deadlines, i, not_after, after),
        Some(index) =>
            index < prefix
            && deadline_eligible(deadlines, index as int, not_after, after)
            && forall|i: int| 0 <= i < prefix && #[trigger] deadline_eligible(deadlines, i, not_after, after) ==>
                deadline_precedes(deadlines, index as int, i),
    }
}

pub open spec fn first_hold_deadline_rule(
    deadlines: Seq<Option<i128>>, not_after: Option<i128>, after: Option<(i128, usize)>,
    result: Option<usize>,
) -> bool {
    prefix_hold_deadline(deadlines, deadlines.len() as int, not_after, after, result)
}

pub open spec fn refresh_after(
    deadlines: Seq<Option<i128>>, selected: Seq<usize>,
) -> Option<(i128, usize)> {
    if selected.len() == 0 {
        None
    } else {
        let index = selected.last();
        Some((deadlines[index as int].unwrap(), index))
    }
}

pub open spec fn hold_refresh_selection_rule(
    deadlines: Seq<Option<i128>>, now: i128, selected: Seq<usize>,
) -> bool {
    &&& selected.len() <= MAX_REFRESH_PER_SWEEP
    &&& forall|i: int| 0 <= i < selected.len() ==>
        #[trigger] first_hold_deadline_rule(
            deadlines, Some(now), refresh_after(deadlines, selected.take(i)), Some(selected[i]))
    &&& selected.len() < MAX_REFRESH_PER_SWEEP ==>
        first_hold_deadline_rule(deadlines, Some(now), refresh_after(deadlines, selected), None)
}

pub open spec fn hold_offset_rule(seconds: u64, nanos: u32, before: bool, result: i128) -> bool {
    let unsigned = seconds as int * 1_000_000_000 + nanos as int;
    if before { result as int + unsigned == 0 } else { result as int == unsigned }
}

}

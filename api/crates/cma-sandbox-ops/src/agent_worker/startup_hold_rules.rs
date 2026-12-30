//! Deadlines and bounded selection for the startup hold cache.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_hold_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_REFRESH_PER_SWEEP: usize = 8;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProbeDeadlines {
    Resuming,
    Closed {
        permit: Option<u64>,
        probe: i128,
        reselect: i128,
        search: i128,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProbeDeadline {
    Probe,
    Reselect,
    Search,
}

// Rule — Only a Closed hold without a permit has a wake. The selected clock
// field is the latest of the three deadlines.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hold_wake_deadline_rule(deadlines, result)))]
pub fn hold_wake_deadline(deadlines: ProbeDeadlines) -> Option<ProbeDeadline> {
    let ProbeDeadlines::Closed {
        permit: None,
        probe,
        reselect,
        search,
    } = deadlines
    else {
        return None;
    };
    if search >= probe && search >= reselect {
        Some(ProbeDeadline::Search)
    } else if reselect >= probe {
        Some(ProbeDeadline::Reselect)
    } else {
        Some(ProbeDeadline::Probe)
    }
}

// Rule — Count exactly the entries observed in the Closed state.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures count_closed_holds_rule(closed@, result)))]
pub fn count_closed_holds(closed: &[bool]) -> usize {
    let mut index = 0;
    let mut count = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= closed@.len(),
        0 <= count <= index,
        count as nat == closed_count(closed@, index as nat),
        decreases closed@.len() - index,
    ))]
    while index < closed.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            reveal_with_fuel(closed_count, 2);
            assert(closed_count(closed@, index as nat + 1)
                == closed_count(closed@, index as nat) + if closed@[index as int] { 1nat } else { 0nat });
        }
        if closed[index] {
            count += 1;
        }
        index += 1;
    }
    count
}

// Rule — Exclude every Closed hold from ordinary work, including those with
// reserved probes. Resuming holds do not exclude ordinary work.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures closed_hold_exclusions_rule(closed@, result@)))]
pub fn closed_hold_exclusions(closed: &[bool]) -> Vec<usize> {
    let mut selected = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= closed@.len(),
        excluded_hold_prefix(closed@, index as int, selected@),
        decreases closed@.len() - index,
    ))]
    while index < closed.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost previous = selected@; }
        if closed[index] {
            selected.push(index);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall|position: int| 0 <= position < selected@.len() implies
                (0 <= #[trigger] selected@[position] < index as int + 1
                    && closed@[selected@[position] as int]) by {
                if position < previous.len() {
                    assert(selected@[position] == previous[position]);
                }
            };
            assert forall|i: usize| (i as int) < index as int + 1 implies
                (#[trigger] selected@.contains(i) <==> closed@[i as int]) by {
                if selected@.contains(i) {
                    let position = choose|position: int| 0 <= position < selected@.len()
                        && selected@[position] == i;
                    assert(closed@[selected@[position] as int]);
                }
                if closed@[i as int] {
                    let position = if i == index {
                        previous.len() as int
                    } else {
                        assert(previous.contains(i));
                        choose|position: int| 0 <= position < previous.len()
                            && previous[position] == i
                    };
                    assert(0 <= position < selected@.len() && selected@[position] == i);
                }
            };
        }
        index += 1;
    }
    selected
}

// Rule — Select the earliest present deadline in the requested range. Equal
// deadlines retain the first item in the ordered snapshot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_hold_deadline_rule(deadlines@, not_after, after, result)))]
pub fn first_hold_deadline(
    deadlines: &[Option<i128>],
    not_after: Option<i128>,
    after: Option<(i128, usize)>,
) -> Option<usize> {
    let mut index = 0;
    let mut best: Option<usize> = None;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= deadlines@.len(),
        prefix_hold_deadline(deadlines@, index as int, not_after, after, best),
        decreases deadlines@.len() - index,
    ))]
    while index < deadlines.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost previous = best; }
        if let Some(deadline) = deadlines[index] {
            let due = match not_after {
                Some(ceiling) => deadline <= ceiling,
                None => true,
            };
            let follows = match after {
                Some((previous, previous_index)) => {
                    deadline > previous || (deadline == previous && index > previous_index)
                }
                None => true,
            };
            let improves = match best {
                Some(earlier) => deadline < deadlines[earlier].unwrap(),
                None => true,
            };
            if due && follows && improves {
                best = Some(index);
            }
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(best == if deadline_eligible(deadlines@, index as int, not_after, after)
                && (previous.is_none()
                    || deadlines@[index as int].unwrap() < deadlines@[previous.unwrap() as int].unwrap())
            { Some(index) } else { previous });
            match best {
                None => {
                    assert forall|i: int| 0 <= i < index as int + 1 implies
                        !#[trigger] deadline_eligible(deadlines@, i, not_after, after) by {
                        if i < index {
                            assert(previous.is_none());
                            assert(!deadline_eligible(deadlines@, i, not_after, after));
                        }
                    }
                },
                Some(winner) => {
                    assert(deadline_eligible(deadlines@, winner as int, not_after, after));
                    assert forall|i: int| 0 <= i < index as int + 1 &&
                        #[trigger] deadline_eligible(deadlines@, i, not_after, after)
                        implies deadline_precedes(deadlines@, winner as int, i) by {
                        if i < index {
                            if let Some(old) = previous {
                                assert(deadline_precedes(deadlines@, old as int, i));
                            }
                        }
                    }
                },
            }
        }
        index += 1;
    }
    best
}

// Rule — Refresh up to eight due entries in deadline order, breaking a tie
// by their position in the ordered Sandbox snapshot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hold_refresh_selection_rule(deadlines@, now, result@)))]
pub fn select_hold_refreshes(deadlines: &[Option<i128>], now: i128) -> Vec<usize> {
    let mut selected = Vec::new();
    let mut after = None;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        selected@.len() <= MAX_REFRESH_PER_SWEEP,
        after == refresh_after(deadlines@, selected@),
        forall|i: int| 0 <= i < selected@.len() ==>
            #[trigger] first_hold_deadline_rule(
                deadlines@, Some(now), refresh_after(deadlines@, selected@.take(i)), Some(selected@[i])),
        decreases MAX_REFRESH_PER_SWEEP - selected@.len(),
    ))]
    while selected.len() < MAX_REFRESH_PER_SWEEP {
        let Some(index) = first_hold_deadline(deadlines, Some(now), after) else {
            return selected;
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost previous = selected@; }
        after = Some((deadlines[index].unwrap(), index));
        selected.push(index);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall|i: int| 0 <= i < selected@.len() implies
                #[trigger] first_hold_deadline_rule(
                    deadlines@, Some(now), refresh_after(deadlines@, selected@.take(i)), Some(selected@[i]))
            by {
                if i < previous.len() {
                    assert(selected@.take(i) =~= previous.take(i));
                    assert(first_hold_deadline_rule(
                        deadlines@, Some(now), refresh_after(deadlines@, previous.take(i)), Some(previous[i])));
                } else {
                    assert(selected@.take(i) =~= previous);
                }
            }
        }
    }
    selected
}

// Rule — A signed clock offset is the exact whole and fractional nanoseconds,
// with a negative sign only when the deadline precedes the reference.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hold_offset_rule(seconds, nanos, before, result)))]
pub fn signed_hold_offset(seconds: u64, nanos: u32, before: bool) -> i128 {
    let magnitude = seconds as i128 * 1_000_000_000 + nanos as i128;
    if before {
        -magnitude
    } else {
        magnitude
    }
}

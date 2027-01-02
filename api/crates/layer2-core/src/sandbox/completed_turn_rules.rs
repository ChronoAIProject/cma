//! Decide which active turn the appended log completes.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("completed_turn_rules_spec.rs");

/// Return the active turn only when the outcome is closed and an appended
/// completion names that exact Agent and turn. The projection borrows the
/// Agent ID and turn from a completion entry and returns `None` for other entries.
// Rule — One exact completion anywhere in a closed outcome's appended list completes its active turn.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires active_turn.is_some() && closed ==> completed_turn_observations(entries, observe),
    ensures completed_turn_rule(active_turn, closed, agent, entries, observe, result),
))]
pub fn completed_turn<'a, T, F: Fn(&'a T) -> Option<(&'a str, u64)>>(
    active_turn: Option<u64>,
    closed: bool,
    agent: &str,
    entries: &'a [T],
    observe: F,
) -> Option<u64> {
    let Some(turn) = active_turn else {
        return None;
    };
    if !closed {
        return None;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant active_turn == Some(turn), closed, index <= entries.len(),
            completed_turn_observations(entries, observe),
            forall |past: int| 0 <= past < index
                ==> !(#[trigger] completion_at(entries, observe, agent, turn, past)),
        decreases entries.len() - index,
    ))]
    while index < entries.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(one_completion_observation(observe, &entries@[index as int]));
        }
        let evidence = observe(&entries[index]);
        let matches = match evidence {
            Some((owner, sequence)) => owner == agent && sequence == turn,
            None => false,
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let row = &entries@[index as int];
            assert forall |other: Option<(&str, u64)>|
                #[trigger] observe.ensures((row,), other) implies other == evidence by {};
            assert(matches == completion_at(entries, observe, agent, turn, index as int));
        }
        if matches {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(exists |i: int| 0 <= i < entries@.len()
                    && #[trigger] completion_at(entries, observe, agent, turn, i));
                assert(completed_turn_rule(active_turn, closed, agent, entries, observe, Some(turn)));
            }
            return Some(turn);
        }
        index += 1;
    }
    None
}

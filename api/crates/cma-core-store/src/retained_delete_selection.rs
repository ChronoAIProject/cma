#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("retained_delete_selection_spec.rs");

/// The observations for one exact admitted tombstone.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RemovedAgentMarker {
    OtherDirectory,
    DeletedAgent,
    ConflictingAgent,
}

/// A parsed Agent-home marker must bind the exact slot outside the reopen roster.
// Rule — An Agent-home marker names its original Home and exact non-surviving slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removed_agent_home_result(slot, incarnation, home, expected_home, slot_allowed, survives, result)))]
pub fn removed_agent_home(
    slot: &str,
    incarnation: &str,
    home: &str,
    expected_home: &str,
    slot_allowed: bool,
    survives: bool,
) -> bool {
    slot_allowed && slot == incarnation && home == expected_home && !survives
}

/// Select every qualified Agent marker in dispatch order, or refuse the whole batch.
// Rule — A conflicting marker anywhere refuses. Otherwise preserve every and only deleted Agent position in dispatch order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures selected_removed_agents(markers@, result)))]
pub fn removed_agent_positions(markers: &[RemovedAgentMarker]) -> Option<Vec<usize>> {
    let mut positions = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= markers.len(),
            valid_markers(markers@, index as int),
            exact_positions(markers@, index as int, positions@),
        decreases markers.len() - index,
    ))]
    while index < markers.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost previous = positions@; }
        match markers[index] {
            RemovedAgentMarker::OtherDirectory => {}
            RemovedAgentMarker::DeletedAgent => positions.push(index),
            RemovedAgentMarker::ConflictingAgent => return None,
        }
        #[cfg(verus_keep_ghost)]
        proof! {
            assert forall|at: int| 0 <= at < positions@.len() implies
                (#[trigger] positions@[at]) < index + 1 && markers@[positions@[at] as int] is DeletedAgent
            by {
                if at < previous.len() {
                    assert(positions@[at] == previous[at]);
                }
            }
            assert forall|at: int, later: int| 0 <= at < later < positions@.len() implies
                (#[trigger] positions@[at]) < (#[trigger] positions@[later])
            by {
                assert(positions@[at] == previous[at]);
                if later < previous.len() {
                    assert(positions@[later] == previous[later]);
                }
            }
            assert forall|position: int| 0 <= position < index + 1
                && (#[trigger] markers@[position] is DeletedAgent) implies
                exists|at: int| 0 <= at < positions@.len() && #[trigger] positions@[at] == position
            by {
                if position == index as int {
                    assert(positions@[previous.len() as int] == position);
                } else {
                    let at = choose|at: int| 0 <= at < previous.len() && #[trigger] previous[at] == position;
                    assert(positions@[at] == position);
                }
            }
        }
        index += 1;
    }
    Some(positions)
}

/// Keep this boot's reservation, or advance the deleted slot's last reservation once.
// Rule — Use the exact positive Delete fence once, reuse the same receiver's fence, and advance only for another qualified boot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_delete_fence_result(delete_fence, previous, result)))]
pub fn retained_delete_fence(
    delete_fence: i64,
    previous: Option<(i64, bool, bool)>,
) -> Option<i64> {
    if delete_fence <= 0 {
        return None;
    }
    match previous {
        None => Some(delete_fence),
        Some((fence, same_receiver, next_receiver)) if fence >= delete_fence => {
            if same_receiver {
                Some(fence)
            } else if next_receiver {
                fence.checked_add(1)
            } else {
                None
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        removed_agent_home, removed_agent_positions, retained_delete_fence, RemovedAgentMarker::*,
    };

    #[test]
    fn selects_all_removed_agent_positions_or_refuses_the_batch() {
        assert_eq!(removed_agent_positions(&[]), Some(vec![]));
        assert_eq!(
            removed_agent_positions(&[OtherDirectory, DeletedAgent, OtherDirectory, DeletedAgent]),
            Some(vec![1, 3]),
        );
        assert_eq!(
            removed_agent_positions(&[DeletedAgent, OtherDirectory, ConflictingAgent]),
            None
        );
    }
    #[test]
    fn reserves_the_delete_fence_then_advances_between_boots() {
        assert_eq!(retained_delete_fence(27, None), Some(27));
        assert_eq!(retained_delete_fence(27, Some((33, true, false))), Some(33));
        assert_eq!(retained_delete_fence(27, Some((33, false, true))), Some(34));
        assert_eq!(retained_delete_fence(27, Some((33, false, false))), None);
        assert_eq!(
            retained_delete_fence(27, Some((i64::MAX, false, true))),
            None
        );
        assert_eq!(retained_delete_fence(0, None), None);
    }
    #[test]
    fn agent_home_requires_the_original_removed_slot() {
        assert!(removed_agent_home("done", "done", "a", "a", true, false));
        assert!(!removed_agent_home(
            "done",
            "different",
            "a",
            "a",
            true,
            false
        ));
        assert!(!removed_agent_home("done", "done", "b", "a", true, false));
        assert!(!removed_agent_home("done", "done", "a", "a", true, true));
    }
}

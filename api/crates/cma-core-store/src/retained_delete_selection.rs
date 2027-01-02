#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::agent_access_requests::collections::contains_text;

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

/// Admit the original Agent-home component only when it is outside the complete reopen roster.
// Rule — Skip other directory classes, refuse a conflicting Agent-home marker, and keep the exact non-surviving slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removed_agent_home_result(component, incarnation, home, expected_home, slot_allowed, retained@, result)))]
pub fn removed_agent_home(
    component: Option<Option<&str>>,
    incarnation: &str,
    home: &str,
    expected_home: &str,
    slot_allowed: bool,
    retained: &[&str],
) -> RemovedAgentMarker {
    match component {
        None => RemovedAgentMarker::OtherDirectory,
        Some(Some(slot))
            if slot_allowed
                && slot == incarnation
                && home == expected_home
                && !contains_text(retained, retained.len(), slot) =>
        {
            RemovedAgentMarker::DeletedAgent
        }
        Some(_) => RemovedAgentMarker::ConflictingAgent,
    }
}

/// The Agent, Workspace and Worktree coordinates returned by the reservation reads.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RemovedAgentLineage<'a> {
    pub slot: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
}

/// Resolve a candidate against its original Delete and all mounted parent coordinates.
// Rule — Require the exact deleted Agent and both parents, then retain only a qualified offline Delete whose Pause fence predates the restore.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removed_agent_evidence_result(&agent, slot, parent, workspace, worktree, qualified, kind, pause, restore, result)))]
pub fn removed_agent_evidence(
    agent: RemovedAgentLineage<'_>,
    slot: &str,
    parent: (&str, &str),
    workspace: Option<(&str, &str, &str)>,
    worktree: Option<(&str, &str, &str, &str)>,
    qualified: bool,
    kind: Option<&str>,
    pause: Option<u64>,
    restore: u64,
) -> RemovedAgentMarker {
    let Some((workspace_id, workspace_sandbox, workspace_owner)) = workspace else {
        return RemovedAgentMarker::ConflictingAgent;
    };
    let Some((worktree_id, worktree_workspace, worktree_sandbox, worktree_owner)) = worktree else {
        return RemovedAgentMarker::ConflictingAgent;
    };
    if !qualified
        || agent.slot != slot
        || agent.sandbox != parent.0
        || agent.owner != parent.1
        || workspace_id != agent.workspace
        || workspace_sandbox != parent.0
        || workspace_owner != parent.1
        || worktree_id != agent.worktree
        || worktree_workspace != agent.workspace
        || worktree_sandbox != parent.0
        || worktree_owner != parent.1
    {
        return RemovedAgentMarker::ConflictingAgent;
    }
    match kind {
        Some(kind) if kind == "offline" => match pause {
            Some(fence) if fence > 0 && fence < restore => RemovedAgentMarker::DeletedAgent,
            _ => RemovedAgentMarker::ConflictingAgent,
        },
        _ => RemovedAgentMarker::OtherDirectory,
    }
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

/// The persisted or currently admitted Runtime coordinates for a Stop reservation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StopReceiver<'a> {
    pub sandbox: &'a str,
    pub home: &'a str,
    pub boot: &'a str,
    pub generation: u64,
}

/// Return the fence and whether it needs a durable write.
// Rule — Reuse a fence only for the exact receiver. Advance on a different boot of the same Home, within the same Sandbox and at a nondecreasing generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_delete_fence_result(delete_fence, previous, &receiver, result)))]
pub fn retained_delete_fence(
    delete_fence: i64,
    previous: Option<(i64, StopReceiver<'_>)>,
    receiver: StopReceiver<'_>,
) -> Option<(i64, bool)> {
    if delete_fence <= 0 {
        return None;
    }
    let Some((fence, prior)) = previous else {
        return Some((delete_fence, true));
    };
    if fence < delete_fence || prior.sandbox != receiver.sandbox || prior.home != receiver.home {
        return None;
    }
    if prior.boot == receiver.boot && prior.generation == receiver.generation {
        return Some((fence, false));
    }
    if prior.boot != receiver.boot && prior.generation <= receiver.generation {
        return match fence.checked_add(1) {
            Some(next) => Some((next, true)),
            None => None,
        };
    }
    None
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
        use super::StopReceiver;
        let prior = StopReceiver {
            sandbox: "sandbox",
            home: "home",
            boot: "one",
            generation: 8,
        };
        let next = StopReceiver {
            boot: "two",
            generation: 9,
            ..prior
        };
        assert_eq!(retained_delete_fence(27, None, prior), Some((27, true)));
        assert_eq!(
            retained_delete_fence(27, Some((33, prior)), prior),
            Some((33, false))
        );
        assert_eq!(
            retained_delete_fence(27, Some((33, prior)), next),
            Some((34, true))
        );
        assert_eq!(
            retained_delete_fence(
                27,
                Some((33, prior)),
                StopReceiver {
                    home: "foreign",
                    ..next
                }
            ),
            None
        );
        assert_eq!(
            retained_delete_fence(
                27,
                Some((33, prior)),
                StopReceiver {
                    generation: 7,
                    ..next
                }
            ),
            None
        );
        assert_eq!(
            retained_delete_fence(27, Some((i64::MAX, prior)), next),
            None
        );
    }

    #[test]
    fn agent_home_requires_the_original_removed_slot() {
        let slot = Some(Some("done"));
        assert!(matches!(
            removed_agent_home(slot, "done", "a", "a", true, &["other"]),
            DeletedAgent
        ));
        assert!(matches!(
            removed_agent_home(slot, "changed", "a", "a", true, &[]),
            ConflictingAgent
        ));
        assert!(matches!(
            removed_agent_home(slot, "done", "b", "a", true, &[]),
            ConflictingAgent
        ));
        assert!(matches!(
            removed_agent_home(slot, "done", "a", "a", true, &["other", "done"]),
            ConflictingAgent
        ));
        assert!(matches!(
            removed_agent_home(Some(None), "done", "a", "a", true, &[]),
            ConflictingAgent
        ));
        assert!(matches!(
            removed_agent_home(None, "done", "a", "a", false, &[]),
            OtherDirectory
        ));
    }

    #[test]
    fn agent_delete_requires_the_original_parents_and_an_earlier_pause_fence() {
        use super::{removed_agent_evidence, RemovedAgentLineage};
        let classify = |workspace, pause| {
            removed_agent_evidence(
                RemovedAgentLineage {
                    slot: "agt",
                    sandbox: "sbx",
                    owner: "owner",
                    workspace: "wks",
                    worktree: "wkt",
                },
                "agt",
                ("sbx", "owner"),
                Some(workspace),
                Some(("wkt", "wks", "sbx", "owner")),
                true,
                Some("offline"),
                Some(pause),
                6,
            )
        };
        assert!(matches!(classify(("wks", "sbx", "owner"), 5), DeletedAgent));
        assert!(matches!(
            classify(("wks", "other", "owner"), 5),
            ConflictingAgent
        ));
        assert!(matches!(
            classify(("wks", "sbx", "owner"), 6),
            ConflictingAgent
        ));
    }
}

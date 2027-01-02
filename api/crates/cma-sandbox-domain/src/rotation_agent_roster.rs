//! Validate the original ordered conversation roster of a retained image rotation.

use cma_types::content_digest::order::{compare, sort_entries};
use cma_types::nonblank;
use core::cmp::Ordering;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rotation_agent_roster_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RotationAgent<'a> {
    pub agent: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
    pub conversation: &'a str,
}

/// Rule — Retain exactly an ascending Agent roster with complete lineage
/// and a distinct retained conversation for each actual row.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures rotation_agent_roster_result(rows, accepted)))]
pub fn rotation_agent_roster(rows: &[RotationAgent<'_>]) -> bool {
    let mut conversations = Vec::with_capacity(rows.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= rows.len(),
        rotation_agent_prefix(rows, index as int),
        conversations@.len() == index,
        forall |position: int| 0 <= position < index ==>
            #[trigger] conversations@[position] == (rows@[position].conversation, ()),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let row = rows[index];
        if !nonblank(row.agent)
            || !nonblank(row.workspace)
            || !nonblank(row.worktree)
            || !nonblank(row.conversation)
            || row.conversation.as_bytes().len() > 512
            || (index > 0
                && !matches!(
                    compare(rows[index - 1].agent.as_bytes(), row.agent.as_bytes()),
                    Ordering::Less
                ))
        {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(!rotation_agent_row(rows, index as int));
                assert(!rotation_agent_prefix(rows, rows.len() as int));
            }
            return false;
        }
        conversations.push((row.conversation, ()));
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(conversations@ =~= rotation_conversation_keys(rows));
    }
    sort_entries(&mut conversations);
    let mut index = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        1 <= index <= conversations.len() + 1,
        rotation_agent_prefix(rows, rows.len() as int),
        ordered_permutation(rotation_conversation_keys(rows), conversations@),
        distinct_rotation_conversation_prefix(conversations@, index as int),
        decreases conversations.len() + 1 - index,
    ))]
    while index < conversations.len() {
        if conversations[index - 1].0 == conversations[index].0 {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(!distinct_rotation_conversation_prefix(conversations@, conversations.len() as int));
            }
            return false;
        }
        index += 1;
    }
    true
}

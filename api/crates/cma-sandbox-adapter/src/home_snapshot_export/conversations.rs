use cma_runtime_wire::{
    home_snapshot_export::HomeSnapshotConversationIdentity, home_volume::identifier,
};

use super::order::snapshot_agent_before;
use super::validation::{snapshot_export_agent_valid, snapshot_export_count_valid};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("conversations_spec.rs");

// Rule — Both identities must be fresh against the whole preceding prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(fresh =>
    requires position < identities.len()
    ensures snapshot_identity_fresh_rule(identities@, position as int, fresh)
))]
pub fn snapshot_identity_is_fresh(
    identities: &[HomeSnapshotConversationIdentity],
    position: usize,
) -> bool {
    let current = &identities[position];
    let mut earlier = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            position < identities.len(),
            earlier <= position,
            current.agent_id@ == identities@[position as int].agent_id@,
            current.conversation_id@ == identities@[position as int].conversation_id@,
            forall |i: int| 0 <= i < earlier ==>
                snapshot_distinct_pair(#[trigger] identities@[i], identities@[position as int]),
        decreases position - earlier,
    ))]
    while earlier < position {
        let prior = &identities[earlier];
        if prior.agent_id.as_str() == current.agent_id.as_str()
            || prior.conversation_id.as_str() == current.conversation_id.as_str()
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!snapshot_distinct_pair(identities@[earlier as int], identities@[position as int]));
            }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(snapshot_distinct_pair(identities@[earlier as int], identities@[position as int]));
        }
        earlier += 1;
    }
    true
}

// Rule — Validate the complete bounded snapshot set in its recorded order.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures snapshot_conversation_set_rule(identities@, accepted)
))]
pub fn snapshot_conversation_set_allowed(identities: &[HomeSnapshotConversationIdentity]) -> bool {
    if !snapshot_export_count_valid(identities.len()) {
        return false;
    }

    let mut position = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            identities.len() <= 256,
            position <= identities.len(),
            forall |i: int| 0 <= i < position ==> #[trigger] snapshot_conversation_at(identities@, i),
        decreases identities.len() - position,
    ))]
    while position < identities.len() {
        let current = &identities[position];
        if !snapshot_export_agent_valid(current.agent_id.as_str().as_bytes())
            || !identifier(current.conversation_id.as_str())
            || !snapshot_identity_is_fresh(identities, position)
            || (position != 0
                && !snapshot_agent_before(
                    identities[position - 1].agent_id.as_str().as_bytes(),
                    current.agent_id.as_str().as_bytes(),
                ))
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!snapshot_conversation_at(identities@, position as int));
            }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(snapshot_conversation_at(identities@, position as int));
        }
        position += 1;
    }
    true
}

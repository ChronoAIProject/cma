use vstd::prelude::*;

use cma_sandbox_ops::{
    agent_worker::restart_capability_rules::restart_capabilities_cover,
    review_rules::Capability,
};

verus! {

pub fn check_restart_capabilities_cover_rule() {
    let only_conversation = (true, false, false, false, false, false);
    let grants = [Capability::Conversation, Capability::Snapshot];
    let incomplete = restart_capabilities_cover(only_conversation, &grants);
    let only_snapshot = (false, true, false, false, false, false);
    let last_only = restart_capabilities_cover(only_snapshot, &grants);
    let both = (true, true, false, false, false, false);
    let available = restart_capabilities_cover(both, &grants);
    let empty: [Capability; 0] = [];
    let no_grants = restart_capabilities_cover(only_snapshot, &empty);
    assert(!incomplete && !last_only && available && no_grants); // checks restart_capabilities_cover_rule with check_restart_capabilities_cover_rule in restart_attempt::restart_qualification_checks_every_required_capability
}

}

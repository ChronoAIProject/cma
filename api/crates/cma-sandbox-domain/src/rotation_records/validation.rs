//! Validate the original rotation identity and its ordered participant roster.

use crate::binding::validation::valid_sha256;
use crate::first_message_shape::valid_first_message_text;
use crate::rotation_records::SandboxRotationAgentIdentity;
use crate::store::runtime_activity::activity_ids_ordered;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("validation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rotation_header_rule(
    sandbox, owner, profile, revision, digest, result
)))]
pub fn rotation_header_valid(
    sandbox: &str,
    owner: &str,
    profile: &str,
    revision: u32,
    digest: &str,
) -> bool {
    valid_first_message_text(sandbox, usize::MAX)
        && valid_first_message_text(owner, usize::MAX)
        && valid_first_message_text(profile, usize::MAX)
        && revision != 0
        && valid_sha256(digest)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rotation_participant_rule(agent, result)))]
pub fn rotation_participant_valid(agent: &SandboxRotationAgentIdentity) -> bool {
    valid_first_message_text(agent.agent_id.as_str(), usize::MAX)
        && valid_first_message_text(agent.workspace_id.as_str(), usize::MAX)
        && valid_first_message_text(agent.worktree_id.as_str(), usize::MAX)
        && valid_first_message_text(&agent.conversation_id, 512)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rotation_participant_prefix_rule(
    agents@, candidate, result
)))]
pub fn rotation_participant_prefix(
    agents: &[SandboxRotationAgentIdentity],
    candidate: &SandboxRotationAgentIdentity,
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= agents.len(),
            forall|i: int| 0 <= i < index ==> rotation_participant_distinct(&agents[i], candidate),
        decreases agents.len() - index,
    ))]
    while index < agents.len() {
        let prior = &agents[index];
        if prior.agent_id.as_str() == candidate.agent_id.as_str()
            || prior.conversation_id.as_str() == candidate.conversation_id.as_str()
        {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rotation_roster_rule(agents@, result)))]
pub fn rotation_roster_valid(agents: &[SandboxRotationAgentIdentity]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= agents.len(),
            forall|i: int| 0 <= i < index ==> rotation_roster_row_valid(agents@, i),
        decreases agents.len() - index,
    ))]
    while index < agents.len() {
        let agent = &agents[index];
        if !rotation_participant_valid(agent) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!rotation_roster_row_valid(agents@, index as int));
            }
            return false;
        }
        if index > 0
            && !activity_ids_ordered(
                agents[index - 1].agent_id.as_str().as_bytes(),
                agent.agent_id.as_str().as_bytes(),
            )
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!rotation_roster_row_valid(agents@, index as int));
            }
            return false;
        }
        if !rotation_participant_prefix(&agents[..index], agent) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!rotation_roster_row_valid(agents@, index as int));
            }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prior_rows = agents@.subrange(0, index as int);
            assert forall|earlier: int| 0 <= earlier < index implies
                rotation_participant_distinct(&agents[earlier], agent) by {
                assert(prior_rows[earlier] == agents[earlier]);
            }
            assert(rotation_roster_row_valid(agents@, index as int));
        }
        index += 1;
    }
    true
}

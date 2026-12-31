use crate::binding::validation::binding_digest_shape;
use crate::first_message_shape::first_message_text_matches;
use crate::store::runtime_activity::order::strict_byte_order;

verus! {

pub open spec fn rotation_header_rule(
    sandbox: &str, owner: &str, profile: &str, revision: u32, digest: &str, result: bool,
) -> bool {
    result <==> {
        &&& first_message_text_matches(sandbox, usize::MAX, true)
        &&& first_message_text_matches(owner, usize::MAX, true)
        &&& first_message_text_matches(profile, usize::MAX, true)
        &&& revision != 0
        &&& binding_digest_shape(digest, true)
    }
}

pub open spec fn rotation_valid_text(value: Seq<char>, max: usize) -> bool {
    vstd::utf8::encode_utf8(value).len() <= max
        && exists|i: int| 0 <= i < value.len() && !(#[trigger] value[i]).is_whitespace()
}

pub open spec fn rotation_participant_rule(agent: &SandboxRotationAgentIdentity, result: bool) -> bool {
    result <==> {
        &&& rotation_valid_text(agent.agent_id.0@, usize::MAX)
        &&& rotation_valid_text(agent.workspace_id.0@, usize::MAX)
        &&& rotation_valid_text(agent.worktree_id.0@, usize::MAX)
        &&& rotation_valid_text(agent.conversation_id@, 512)
    }
}

pub open spec fn rotation_participant_distinct(
    prior: &SandboxRotationAgentIdentity, candidate: &SandboxRotationAgentIdentity,
) -> bool {
    prior.agent_id.0@ != candidate.agent_id.0@ && prior.conversation_id@ != candidate.conversation_id@
}

pub open spec fn rotation_participant_prefix_rule(
    agents: Seq<SandboxRotationAgentIdentity>, candidate: &SandboxRotationAgentIdentity, result: bool,
) -> bool {
    result <==> forall|i: int| 0 <= i < agents.len() ==> rotation_participant_distinct(&agents[i], candidate)
}

pub open spec fn rotation_roster_row_valid(agents: Seq<SandboxRotationAgentIdentity>, index: int) -> bool {
    let agent = &agents[index];
    &&& rotation_participant_rule(agent, true)
    &&& (index > 0 ==> strict_byte_order(
        vstd::utf8::encode_utf8(agents[index - 1].agent_id.0@),
        vstd::utf8::encode_utf8(agent.agent_id.0@),
    ))
    &&& forall|prior: int| 0 <= prior < index ==> rotation_participant_distinct(&agents[prior], agent)
}

pub open spec fn rotation_roster_rule(agents: Seq<SandboxRotationAgentIdentity>, result: bool) -> bool {
    result <==> forall|index: int| 0 <= index < agents.len() ==> rotation_roster_row_valid(agents, index)
}

}

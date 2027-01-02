use cma_sandbox_domain::rotation_agent_roster::*;
use cma_types::resource_access::has_non_whitespace;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn rotation_roster_requires_original_order_lineage_and_unique_conversations(value: &str, missing: &str)
    requires has_non_whitespace(value@), !has_non_whitespace(missing@), value.spec_bytes().len() <= 512,
{
    let empty: &[RotationAgent<'_>] = &[];
    let valid: &[RotationAgent<'_>] = &[RotationAgent {
        agent: value, workspace: value, worktree: value, conversation: value,
    }];
    let broken: &[RotationAgent<'_>] = &[RotationAgent {
        agent: value, workspace: value, worktree: missing, conversation: value,
    }];
    proof {
        assert(rotation_agent_prefix(empty, 0));
        assert(rotation_agent_row(valid, 0));
        assert(rotation_agent_prefix(valid, 1));
        assert(!rotation_agent_row(broken, 0));
        assert(!rotation_agent_prefix(broken, 1));
    }
    let no_agents = rotation_agent_roster(empty);
    let one = rotation_agent_roster(valid);
    let refused = rotation_agent_roster(broken);
    assert(no_agents && one && !refused); // checks rotation_agent_roster_result as rotation_agent_roster_result with rotation_agent_roster_client::rotation_roster_requires_original_order_lineage_and_unique_conversations in rotation_agent_roster::rotation_roster_requires_original_order_lineage_and_unique_conversations
}

}

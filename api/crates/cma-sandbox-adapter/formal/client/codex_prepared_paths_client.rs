use cma_sandbox_adapter::codex_prepared_paths::{codex_home_binding, prepared_agent_home};
use vstd::prelude::*;

verus! {

pub fn check_prepared_agent_home(root: &str, slot: &str) {
    let path = prepared_agent_home(root, slot);
    let ghost suffix = "/"@ + slot@ + "/home"@;
    assert(path@.take(root@.len() as int) =~= root@ && path@.skip(root@.len() as int) =~= suffix); // checks codex_prepared_home_rule with check_prepared_agent_home in codex_home_plan_boundaries
    let fixed = prepared_agent_home("/home/cma/.cma/agents", "agent-7");
    assert(fixed@ =~= "/home/cma/.cma/agents"@ + "/"@ + "agent-7"@ + "/home"@);
}

pub fn check_codex_home_binding(root: &str, slot: &str, home: &str) {
    let allowed = codex_home_binding(root, slot, home);
    let expected = prepared_agent_home(root, slot);
    let ghost differs = home@.len() != expected@.len()
        || exists |i: int| 0 <= i < home@.len() && i < expected@.len()
            && #[trigger] home@[i] != expected@[i];
    assert(!allowed == differs) by { // checks codex_home_binding_rule with check_codex_home_binding in codex_home_plan_boundaries
        if !differs {
            assert(home@ =~= expected@);
        }
    };
    proof {
        reveal_strlit("/");
        reveal_strlit("");
        assert("/"@.len() == 1 && ""@.len() == 0);
    }
    let exact = prepared_agent_home("/home/cma/.cma/agents", "agent-7");
    let accepted = codex_home_binding("/home/cma/.cma/agents", "agent-7", exact.as_str());
    let changed = codex_home_binding("/home/cma/.cma/agents", "agent-7", "");
    assert(accepted && !changed);
}

}

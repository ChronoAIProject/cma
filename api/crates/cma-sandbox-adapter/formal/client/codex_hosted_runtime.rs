use cma_runtime_wire::agent::PermissionLevel;
use cma_sandbox_adapter::codex_hosted_runtime_policy::codex_hosted_open;
use vstd::prelude::*;

verus! {

pub fn check_codex_hosted_open(permission: PermissionLevel, owner: bool) {
    let guarded = codex_hosted_open(PermissionLevel::Guarded, false);
    let autonomous = codex_hosted_open(PermissionLevel::Autonomous, true);
    let settings = codex_hosted_open(permission, owner);
    proof {
        reveal_strlit("read-only");
        reveal_strlit("agent-full-access");
        assert("read-only"@.len() == 9 && "agent-full-access"@.len() == 17);
    }
    let ghost permission_exact = (settings.0@ == "read-only"@) == (permission is Guarded);
    let ghost concrete = (guarded.0@, guarded.1) == ("read-only"@, false)
        && (autonomous.0@, autonomous.1) == ("agent-full-access"@, true);
    assert(concrete && permission_exact && settings.1 == owner); // checks codex_hosted_open_rule with check_codex_hosted_open in codex_hosted_runtime_boundaries
}

}

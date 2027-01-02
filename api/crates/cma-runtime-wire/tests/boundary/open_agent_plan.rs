use cma_runtime_wire::open_agent_plan::{open_agent_plan_admission, OpenAgentPlanAdmission::*};

#[test]
fn open_plan_reads_the_digest_only_for_canonical_keys_and_checks_the_original_path() {
    let key = "a".repeat(64);
    let path = "/home/cma/workspace/.worktrees/branch";
    assert_eq!(
        open_agent_plan_admission(&key, None, "other", path),
        ReadDigest
    );
    assert_eq!(
        open_agent_plan_admission(&"A".repeat(64), None, path, path),
        Refuse
    );
    assert_eq!(
        open_agent_plan_admission(&key, Some(("pinned", "pinned")), path, path),
        Render
    );
    assert_eq!(
        open_agent_plan_admission(&key, Some(("pinned", "computed")), path, path),
        Refuse
    );
    assert_eq!(
        open_agent_plan_admission(&key, Some(("pinned", "pinned")), "other", path),
        Refuse
    );
}

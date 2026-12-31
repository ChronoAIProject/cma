use cma_sandbox_adapter::{
    codex_home::expected_home, codex_home_identity::*, codex_home_plan::*, codex_prepared_paths::*,
};

#[test]
fn codex_home_plan_boundaries() {
    assert!(codex_home_component(b"Agent-7_"));
    assert!(!codex_home_component(b"Agent/child"));
    assert!(!codex_home_component(b""));
    assert!(codex_skill_digest(&[b'F'; 64]));
    assert!(!codex_skill_digest(&[b'F'; 63]));
    assert!(!codex_skill_digest(&[b'G'; 64]));
    assert!(codex_worktree_shape(&[
        "",
        "home",
        "cma",
        "repo",
        ".worktrees",
        "work"
    ]));
    assert!(!codex_worktree_shape(&[
        "",
        "home",
        "cma",
        "repo",
        ".worktrees",
        ".."
    ]));
    assert_eq!(
        prepared_agent_home("/home/cma/.cma/agents", "agent-7"),
        "/home/cma/.cma/agents/agent-7/home"
    );
    assert_eq!(
        expected_home(&cma_runtime_wire::agent::AgentSlot("agent-7".into())),
        "/home/cma/.cma/agents/agent-7/home"
    );
    assert!(codex_home_binding(
        "/home/cma/.cma/agents",
        "agent-7",
        "/home/cma/.cma/agents/agent-7/home"
    ));
    assert!(!codex_home_binding(
        "/home/cma/.cma/agents",
        "agent-7",
        "/home/cma/.cma/agents/agent-8/home"
    ));

    assert!(codex_skill_claim(&[b'f'; 64], "archive"));
    assert!(!codex_skill_claim(&[b'f'; 63], "archive"));
    assert!(!codex_skill_claim(&[b'f'; 64], ""));
    assert!(codex_skill_name(b"skill", 5));
    assert!(codex_skill_name(&[b'a'; 256], 256));
    assert!(!codex_skill_name(&[b'a'; 257], 257));
    assert!(!codex_skill_name(b" skill", 5));
    assert!(!codex_skill_name(b"a\x1f", 2));
    assert!(!codex_skill_name("a\u{009f}".as_bytes(), 3));
    assert!(codex_skill_name("ß".as_bytes(), 2));

    assert!(codex_fallback_link(false, false));
    assert!(!codex_fallback_link(true, false));
    assert!(!codex_fallback_link(false, true));
    assert!(matches!(
        codex_launch_plan(true, false),
        Some(CodexLaunchPlan::IsolatedManaged)
    ));
    assert!(matches!(
        codex_launch_plan(false, false),
        Some(CodexLaunchPlan::SharedManaged)
    ));
    assert!(matches!(
        codex_launch_plan(false, true),
        Some(CodexLaunchPlan::SharedCredential)
    ));
    assert!(codex_launch_plan(true, true).is_none());
}

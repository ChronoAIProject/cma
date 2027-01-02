use cma_operation_runner::fenced_timeout::start_agent_memory::{
    memory_startup_hierarchy_matches, MemoryStartupSandbox, MemoryStartupWorkspace,
    MemoryStartupWorktree,
};
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus, WorktreeStatus};
use vstd::prelude::*;

verus! {

pub fn check_memory_startup_hierarchy() {
    proof! {
        reveal_strlit("owner");
        reveal_strlit("other");
        reveal_strlit("commit");
        reveal_strlit("base");
        reveal_strlit("");
        assert("owner"@ != "other"@);
        assert("commit"@ != "base"@);
        assert(""@.len() == 0);
        assert("base"@.len() > 0);
    }
    let sandbox = MemoryStartupSandbox {
        id: "sandbox", owner: "owner", status: SandboxStatus::Active, runtime: Some(1u8),
    };
    let workspace = MemoryStartupWorkspace {
        id: "workspace", owner: "owner", sandbox: "sandbox",
        status: WorkspaceStatus::Ready, commit: Some("commit"),
    };
    let worktree = MemoryStartupWorktree {
        owner: "owner", sandbox: "sandbox", workspace: "workspace",
        agent: Some("agent"), status: WorktreeStatus::Ready, base: "",
    };
    let foreign_owner = MemoryStartupSandbox {
        id: "sandbox", owner: "other", status: SandboxStatus::Active, runtime: Some(1u8),
    };
    let other_base = MemoryStartupWorktree {
        owner: "owner", sandbox: "sandbox", workspace: "workspace",
        agent: Some("agent"), status: WorktreeStatus::Ready, base: "base",
    };
    let missing_commit = MemoryStartupWorkspace {
        id: "workspace", owner: "owner", sandbox: "sandbox",
        status: WorkspaceStatus::Ready, commit: None,
    };
    let paused = MemoryStartupSandbox::<u8> {
        id: "sandbox", owner: "owner", status: SandboxStatus::Paused, runtime: None,
    };
    let accepted = memory_startup_hierarchy_matches(
        "agent", "owner", WorktreeStatus::Ready, sandbox, workspace, worktree,
    );
    let owner_break = memory_startup_hierarchy_matches(
        "agent", "owner", WorktreeStatus::Ready, foreign_owner, MemoryStartupWorkspace {
            id: "workspace", owner: "owner", sandbox: "sandbox",
            status: WorkspaceStatus::Ready, commit: Some("commit"),
        },
        MemoryStartupWorktree {
            owner: "owner", sandbox: "sandbox", workspace: "workspace",
            agent: Some("agent"), status: WorktreeStatus::Ready, base: "",
        },
    );
    let checkout_break = memory_startup_hierarchy_matches(
        "agent", "owner", WorktreeStatus::Ready,
        MemoryStartupSandbox {
            id: "sandbox", owner: "owner", status: SandboxStatus::Active, runtime: Some(1u8),
        },
        MemoryStartupWorkspace {
            id: "workspace", owner: "owner", sandbox: "sandbox",
            status: WorkspaceStatus::Ready, commit: Some("commit"),
        },
        other_base,
    );
    let absent_commit = memory_startup_hierarchy_matches(
        "agent", "owner", WorktreeStatus::Ready,
        MemoryStartupSandbox {
            id: "sandbox", owner: "owner", status: SandboxStatus::Active, runtime: Some(1u8),
        },
        missing_commit,
        MemoryStartupWorktree {
            owner: "owner", sandbox: "sandbox", workspace: "workspace",
            agent: Some("agent"), status: WorktreeStatus::Ready, base: "",
        },
    );
    let quiet = memory_startup_hierarchy_matches(
        "agent", "owner", WorktreeStatus::Ready, paused,
        MemoryStartupWorkspace {
            id: "workspace", owner: "owner", sandbox: "sandbox",
            status: WorkspaceStatus::Ready, commit: Some("commit"),
        },
        MemoryStartupWorktree {
            owner: "owner", sandbox: "sandbox", workspace: "workspace",
            agent: Some("agent"), status: WorktreeStatus::Ready, base: "",
        },
    );
    let ghost kept = accepted && !owner_break && !checkout_break && !absent_commit && !quiet;
    assert(kept); // checks memory_startup_hierarchy_result with start_agent_memory_hierarchy_client::check_memory_startup_hierarchy in start_agent_memory::memory_startup_hierarchy_checks_checkout_and_all_parent_links
}

}

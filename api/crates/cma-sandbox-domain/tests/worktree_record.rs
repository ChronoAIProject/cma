//! What a stored Worktree must fulfil, and how its status changes.
use cma_sandbox_domain::status::{WorkspaceStatus, WorktreeStatus};
use cma_sandbox_domain::worktree::record::{
    is_worktree_path, worktree_accepted, WorktreeForm, WorktreeParent,
};
use cma_sandbox_domain::worktree::{Worktree, WorktreeWorkspace};
use cma_sandbox_domain::SandboxModelError as Error;
use cma_types::{AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId};

const STATUSES: [WorktreeStatus; 5] = [
    WorktreeStatus::Creating,
    WorktreeStatus::Ready,
    WorktreeStatus::Failed,
    WorktreeStatus::Removing,
    WorktreeStatus::Removed,
];
const FORM: Error = Error::InvalidValue { field: "worktree" };

fn tree() -> Worktree {
    Worktree {
        id: WorktreeId("tree".into()),
        workspace_id: WorkspaceId("space".into()),
        sandbox_id: SandboxId("sandbox".into()),
        owner: SubjectId("owner".into()),
        name: "wt-3".into(),
        path: "/home/cma/project/.worktrees/wt-3".into(),
        branch: "cma/wt-3".into(),
        base_commit: "commit".into(),
        status: WorktreeStatus::Creating,
        agent_id: Some(AgentId("agent".into())),
        revision: 7,
    }
}

struct Space(WorkspaceId, SandboxId, SubjectId, String, WorkspaceStatus);

impl WorktreeWorkspace for Space {
    fn id(&self) -> &WorkspaceId {
        &self.0
    }
    fn sandbox_id(&self) -> &SandboxId {
        &self.1
    }
    fn owner(&self) -> &SubjectId {
        &self.2
    }
    fn name(&self) -> &str {
        &self.3
    }
    fn status(&self) -> WorkspaceStatus {
        self.4
    }
}

fn space() -> Space {
    Space(
        WorkspaceId("space".into()),
        SandboxId("sandbox".into()),
        SubjectId("owner".into()),
        "project".into(),
        WorkspaceStatus::Ready,
    )
}

#[test]
fn a_worktree_lies_in_its_workspace() {
    let path = |path: &str| is_worktree_path(path, "wörk", "wt-3");
    assert!(path("/home/cma/wörk/.worktrees/wt-3"));
    for other in [
        "",
        "/home/cma/",
        "/home/cma/wörk",
        "/home/cma/wörk/.worktrees/",
        "/home/cma/wörk/.worktrees/wt-30",
        "/home/cma/wörk/.worktrees/wt-3/",
        "/home/cma/work/.worktrees/wt-3",
        "/home/cma/wörk/worktrees/wt-3",
        "home/cma/wörk/.worktrees/wt-3",
    ] {
        assert!(!path(other), "{other}");
    }
}

#[test]
fn a_worktree_belongs_to_a_ready_workspace() {
    let lineage = Error::Prerequisite {
        resource: "worktree",
        detail: "workspace lineage does not match",
    };
    let busy = Error::Prerequisite {
        resource: "worktree",
        detail: "workspace is not ready",
    };
    assert_eq!(tree().validate_prerequisites(&space()), Ok(()));
    let changes: [(fn(&mut Worktree), &Error); 14] = [
        (
            |tree| tree.workspace_id = WorkspaceId("other".into()),
            &lineage,
        ),
        (|tree| tree.sandbox_id = SandboxId("other".into()), &lineage),
        (|tree| tree.owner = SubjectId("other".into()), &lineage),
        (|tree| tree.name = "wt-0".into(), &FORM),
        (|tree| tree.name = "wt-".into(), &FORM),
        (|tree| tree.name = "main".into(), &FORM),
        (|tree| tree.name = "wt-4".into(), &FORM),
        (
            |tree| tree.path = "/home/cma/project/.worktrees/wt-4".into(),
            &FORM,
        ),
        (|tree| tree.path = "/home/cma/project".into(), &FORM),
        (|tree| tree.branch = "wt-3".into(), &FORM),
        (|tree| tree.branch = "cma/wt-33".into(), &FORM),
        (|tree| tree.base_commit = String::new(), &FORM),
        (|tree| tree.base_commit = " \u{3000}\n".into(), &FORM),
        (|tree| tree.revision = 0, &FORM),
    ];
    for (place, (change, error)) in changes.iter().enumerate() {
        let mut changed = tree();
        change(&mut changed);
        assert_eq!(
            changed.validate_prerequisites(&space()),
            Err((*error).clone()),
            "{place}"
        );
        for status in [
            WorkspaceStatus::Preparing,
            WorkspaceStatus::Removing,
            WorkspaceStatus::Failed,
            WorkspaceStatus::Removed,
        ] {
            let mut parent = space();
            parent.4 = status;
            let expected = if **error == lineage { &lineage } else { &busy };
            assert_eq!(
                changed.validate_prerequisites(&parent),
                Err(expected.clone()),
                "{place}"
            );
        }
    }
    let parent = WorktreeParent {
        workspace: "space",
        sandbox: "sandbox",
        owner: "owner",
        name: "project",
        status: WorkspaceStatus::Ready,
    };
    let numbered = WorktreeForm {
        workspace: "space",
        sandbox: "sandbox",
        owner: "owner",
        name: "wt-+007",
        path: "/home/cma/project/.worktrees/wt-+007",
        branch: "cma/wt-+007",
        base_commit: "c",
        revision: 1,
    };
    assert_eq!(worktree_accepted(parent, numbered), Ok(()));
}

fn allowed(from: WorktreeStatus, to: WorktreeStatus) -> bool {
    use WorktreeStatus::*;
    matches!(
        (from, to),
        (Creating, Ready | Failed) | (Ready | Failed, Removing) | (Removing, Removed)
    )
}

#[test]
fn a_worktree_moves_one_step_with_one_revision() {
    for from in STATUSES {
        for to in STATUSES {
            for revision in [0, 7, u64::MAX] {
                let before = Worktree {
                    status: from,
                    revision,
                    ..tree()
                };
                let mut after = before.clone();
                let result = after.transition(to);
                if !allowed(from, to) {
                    let error = result.unwrap_err();
                    assert_eq!(
                        error,
                        Error::InvalidTransition {
                            resource: "worktree",
                            from: from.name(),
                            to: to.name()
                        }
                    );
                    assert_eq!(after, before);
                } else if revision == u64::MAX {
                    assert_eq!(
                        result,
                        Err(Error::InvalidValue {
                            field: "worktree.revision"
                        })
                    );
                    assert_eq!(after, before);
                } else {
                    assert_eq!(result, Ok(()));
                    assert_eq!(
                        after,
                        Worktree {
                            status: to,
                            revision: revision + 1,
                            ..before
                        }
                    );
                }
            }
        }
    }
}

#[test]
fn an_unfinished_agent_worktree_is_removed() {
    for status in STATUSES {
        for agent_id in [None, Some(AgentId("agent".into()))] {
            for revision in [7, u64::MAX] {
                let before = Worktree {
                    status,
                    agent_id: agent_id.clone(),
                    revision,
                    ..tree()
                };
                let mut after = before.clone();
                let result = after.remove_abandoned_agent_worktree();
                if status != WorktreeStatus::Creating || agent_id.is_none() {
                    assert_eq!((result, after), (Err(FORM), before));
                } else if revision == u64::MAX {
                    let full = Error::InvalidValue {
                        field: "worktree.revision",
                    };
                    assert_eq!((result, after), (Err(full), before));
                } else {
                    let removing = Worktree {
                        status: WorktreeStatus::Removing,
                        revision: 8,
                        ..before
                    };
                    assert_eq!((result, after), (Ok(()), removing));
                }
            }
        }
    }
}

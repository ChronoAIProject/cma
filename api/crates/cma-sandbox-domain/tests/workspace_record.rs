//! What a stored Workspace must fulfil, and how its status changes.
use cma_sandbox_domain::execution::ProvisioningExecution;
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::profiles::WorkspaceProfileRef;
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus};
use cma_sandbox_domain::typed_failure::TypedFailure;
use cma_sandbox_domain::workspace::record::{
    is_workspace_path, workspace_accepted, workspace_origin_accepted, workspace_step,
    WorkspaceForm, WorkspaceParent, WorkspaceStep,
};
use cma_sandbox_domain::workspace::{Workspace, WorkspaceOrigin, WorkspaceSandbox};
use cma_sandbox_domain::workspace_work::WorkspaceWorkState;
use cma_sandbox_domain::SandboxModelError as Error;
use cma_types::{SandboxId, SubjectId};

const STATUSES: [WorkspaceStatus; 5] = [
    WorkspaceStatus::Preparing,
    WorkspaceStatus::Ready,
    WorkspaceStatus::Removing,
    WorkspaceStatus::Failed,
    WorkspaceStatus::Removed,
];

fn invalid<T>(field: &'static str) -> Result<T, Error> {
    Err(Error::InvalidValue { field })
}

#[test]
fn a_workspace_lies_in_the_home() {
    assert!(is_workspace_path("/home/cma/wörk", "wörk"));
    for other in [
        "",
        "/home/cma/",
        "/home/cma/work",
        "/home/cma/wörk/",
        "/home/cma/wörk2",
        "home/cma/wörk",
        "/home/cma//wörk",
    ] {
        assert!(!is_workspace_path(other, "wörk"), "{other}");
    }
}

#[test]
fn a_workspace_names_its_origin() {
    let limits = ProvisioningExecution::default();
    let zero = ProvisioningExecution {
        clone_depth: 0,
        ..limits
    };
    for (origin, named) in [
        (None, true),
        (Some("launch-1"), true),
        (Some(""), false),
        (Some(" \u{3000}"), false),
        (Some("a\u{7f}"), false),
    ] {
        let expected = if named {
            Ok(())
        } else {
            invalid("workspace.origin")
        };
        assert_eq!(workspace_origin_accepted(None, origin), expected);
        assert_eq!(workspace_origin_accepted(Some(limits), origin), expected);
        assert_eq!(
            workspace_origin_accepted(Some(zero), origin),
            invalid("provisioning.execution")
        );
    }
    let long = "é".repeat(64);
    assert_eq!(workspace_origin_accepted(None, Some(&long)), Ok(()));
    let longer = format!("{long}a");
    assert_eq!(
        workspace_origin_accepted(None, Some(&longer)),
        invalid("workspace.origin")
    );
}

#[test]
fn a_workspace_belongs_to_a_sandbox_in_the_asked_status() {
    let parent = WorkspaceParent {
        sandbox: "sandbox",
        owner: "owner",
        status: SandboxStatus::Active,
    };
    let space = WorkspaceForm {
        sandbox: "sandbox",
        owner: "owner",
        name: "project",
        path: "/home/cma/project",
        execution: None,
        origin: Some("launch"),
        revision: 1,
        next_fence: 1,
        next_worktree_number: 1,
    };
    let lineage: Result<(), Error> = Err(Error::Prerequisite {
        resource: "workspace",
        detail: "sandbox lineage does not match",
    });
    let status: Result<(), Error> = Err(Error::Prerequisite {
        resource: "workspace",
        detail: "sandbox is not active",
    });
    // Each change stands before the ones below it.
    let changes: [(fn(&mut WorkspaceForm<'_>), Result<(), Error>); 9] = [
        (|space| space.sandbox = "other", lineage.clone()),
        (|space| space.owner = "other", lineage.clone()),
        (|space| space.name = "-project", invalid("workspace.name")),
        (
            |space| {
                space.execution = Some(ProvisioningExecution {
                    clone_depth: 0,
                    ..ProvisioningExecution::default()
                })
            },
            invalid("provisioning.execution"),
        ),
        (|space| space.origin = Some(""), invalid("workspace.origin")),
        (
            |space| space.path = "/home/cma/other",
            invalid("workspace.path"),
        ),
        (|space| space.revision = 0, invalid("workspace.path")),
        (|space| space.next_fence = 0, invalid("workspace.work")),
        (
            |space| space.next_worktree_number = 0,
            invalid("workspace.work"),
        ),
    ];
    assert_eq!(
        workspace_accepted(parent, space, SandboxStatus::Active),
        Ok(())
    );
    for (place, (change, expected)) in changes.iter().enumerate() {
        let mut changed = space;
        change(&mut changed);
        assert_eq!(
            workspace_accepted(parent, changed, SandboxStatus::Active),
            *expected
        );
        let other = if *expected == lineage {
            &lineage
        } else {
            &status
        };
        assert_eq!(
            workspace_accepted(parent, changed, SandboxStatus::Paused),
            *other
        );
        for (later, _) in &changes[place + 1..] {
            let mut both = space;
            later(&mut both);
            change(&mut both);
            assert_eq!(
                workspace_accepted(parent, both, SandboxStatus::Active),
                *expected,
                "{place}"
            );
        }
    }
    let all = [
        SandboxStatus::Provisioning,
        SandboxStatus::Active,
        SandboxStatus::Pausing,
        SandboxStatus::Paused,
        SandboxStatus::Reviving,
        SandboxStatus::Rotating,
        SandboxStatus::Retiring,
        SandboxStatus::Failed,
        SandboxStatus::Retired,
    ];
    for own in all {
        for asked in all {
            let expected = if own == asked { Ok(()) } else { status.clone() };
            assert_eq!(
                workspace_accepted(
                    WorkspaceParent {
                        status: own,
                        ..parent
                    },
                    space,
                    asked
                ),
                expected
            );
        }
    }
}

#[test]
fn a_status_change_writes_one_revision() {
    use WorkspaceStatus::*;
    for from in STATUSES {
        for next in STATUSES {
            for commit in [None, Some("commit")] {
                for failure in [None, Some(&1u8)] {
                    for revision in [1, u64::MAX] {
                        let allowed = matches!(
                            (from, next),
                            (Preparing, Ready | Failed | Removing)
                                | (Ready | Failed, Removing)
                                | (Removing, Removed | Failed)
                        );
                        let expected = if (next == Failed) != failure.is_some() {
                            invalid("workspace.failed")
                        } else if !allowed {
                            Err(Error::InvalidTransition {
                                resource: "workspace",
                                from: from.name(),
                                to: next.name(),
                            })
                        } else if next == Ready && commit.is_none() {
                            invalid("workspace.resolved_commit")
                        } else if revision == u64::MAX {
                            invalid("workspace.revision")
                        } else {
                            Ok(WorkspaceStep {
                                status: next,
                                revision: 2,
                                ready: next == Ready,
                                removed: next == Removed,
                            })
                        };
                        assert_eq!(
                            workspace_step(from, revision, commit, next, failure),
                            expected
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn each_origin_gives_its_own_operation() {
    for (origin, operation) in [
        (WorkspaceOrigin::Manual, None),
        (WorkspaceOrigin::SandboxProfile { index: 3 }, None),
        (
            WorkspaceOrigin::Trigger {
                launch_id: "launch".into(),
            },
            Some("launch"),
        ),
        (
            WorkspaceOrigin::Lifecycle {
                operation_id: "operation".into(),
            },
            Some("operation"),
        ),
    ] {
        // A new variant must be added here.
        match &origin {
            WorkspaceOrigin::Manual
            | WorkspaceOrigin::SandboxProfile { .. }
            | WorkspaceOrigin::Trigger { .. }
            | WorkspaceOrigin::Lifecycle { .. } => {}
        }
        assert_eq!(origin.operation(), operation);
    }
}

fn workspace() -> Workspace {
    serde_json::from_value(serde_json::json!({
        "id": "space", "sandbox_id": "sandbox", "owner": "owner",
        "origin": {"type": "trigger", "launch_id": "launch"},
        "profile": {
            "id": "profile", "revision": 1, "digest": "b".repeat(64),
            "content": {
                "location": {"type": "directory", "name": "project"},
                "name": "project", "setup_commands": [], "agent_profiles": []
            }
        },
        "name": "project", "path": "/home/cma/project", "source": {"type": "empty"},
        "status": "preparing", "work": WorkspaceWorkState::new("created".into()),
        "next_worktree_number": 1, "created_at": "created", "revision": 7
    }))
    .unwrap()
}

fn failure(class: &str) -> TypedFailure {
    TypedFailure {
        class: class.into(),
        detail: "detail".into(),
    }
}

#[test]
fn a_status_change_writes_only_its_fields() {
    let given = failure("class");
    for from in STATUSES {
        for next in STATUSES {
            for failed in [None, Some(given.clone())] {
                for commit in [None, Some("c".repeat(40))] {
                    let mut before = workspace();
                    before.status = from;
                    before.resolved_commit = commit.clone();
                    before.ready_at = Some("ready".into());
                    before.removed_at = Some("removed".into());
                    before.failed = Some(failure("earlier"));
                    let mut after = before.clone();
                    let result = after.transition(next, "now".into(), failed.clone());
                    let step = workspace_step(from, 7, commit.as_deref(), next, failed.as_ref());
                    assert_eq!(result, step.clone().map(|_| ()));
                    let mut expected = before;
                    if step.is_ok() {
                        expected.status = next;
                        expected.revision = 8;
                        expected.failed = failed.clone();
                        match next {
                            WorkspaceStatus::Ready => expected.ready_at = Some("now".into()),
                            WorkspaceStatus::Removed => expected.removed_at = Some("now".into()),
                            _ => {}
                        }
                    }
                    assert_eq!(after, expected);
                }
            }
        }
    }
}

#[test]
fn a_resolved_commit_is_stored_in_lower_case() {
    let before = workspace();
    for (commit, valid) in [
        ("AbCdEf0123".repeat(4), true),
        ("a".repeat(64), true),
        ("a".repeat(39), false),
        ("a".repeat(41), false),
        ("g".repeat(40), false),
        (String::new(), false),
    ] {
        let mut after = before.clone();
        let result = after.record_resolved_commit(commit.clone());
        let mut expected = before.clone();
        if valid {
            assert_eq!(result, Ok(()));
            expected.resolved_commit = Some(commit.to_lowercase());
        } else {
            assert_eq!(result, invalid("workspace.resolved_commit"));
        }
        assert_eq!(after, expected);
    }
}

struct Parent(SandboxId, SubjectId, SandboxStatus);

impl WorkspaceSandbox for Parent {
    fn sandbox_id(&self) -> &SandboxId {
        &self.0
    }
    fn owner(&self) -> &SubjectId {
        &self.1
    }
    fn status(&self) -> SandboxStatus {
        self.2
    }
    fn workspace_profiles(&self) -> &[WorkspaceProfileRef] {
        &[]
    }
}

#[test]
fn a_stored_workspace_passes_its_own_parts() {
    let parent = |sandbox: &str, owner: &str, status| {
        Parent(SandboxId(sandbox.into()), SubjectId(owner.into()), status)
    };
    let own = parent("sandbox", "owner", SandboxStatus::Active);
    assert_eq!(workspace().validate_prerequisites(&own), Ok(()));
    let paused = parent("sandbox", "owner", SandboxStatus::Paused);
    assert_eq!(
        workspace().validate_for_admission(&paused, SandboxStatus::Paused),
        Ok(())
    );
    assert!(workspace().validate_prerequisites(&paused).is_err());
    for other in [
        parent("owner", "sandbox", SandboxStatus::Active),
        parent("other", "owner", SandboxStatus::Active),
        parent("sandbox", "other", SandboxStatus::Active),
    ] {
        assert!(workspace().validate_prerequisites(&other).is_err());
    }
    let changes: [(fn(&mut Workspace), &str); 7] = [
        (|space| space.name = "other".into(), "workspace.path"),
        (
            |space| space.path = "/home/cma/other".into(),
            "workspace.path",
        ),
        (|space| space.revision = 0, "workspace.path"),
        (|space| space.work.next_fence = 0, "workspace.work"),
        (|space| space.next_worktree_number = 0, "workspace.work"),
        (
            |space| {
                space.origin = WorkspaceOrigin::Lifecycle {
                    operation_id: String::new(),
                }
            },
            "workspace.origin",
        ),
        (
            |space| {
                space.work.execution = Some(ProvisioningExecution {
                    clone_depth: 0,
                    ..ProvisioningExecution::default()
                })
            },
            "provisioning.execution",
        ),
    ];
    for (change, field) in changes {
        let mut changed = workspace();
        change(&mut changed);
        let refused = Err(Error::InvalidValue { field });
        assert_eq!(changed.validate_prerequisites(&own), refused);
        let origin = matches!(field, "workspace.origin" | "provisioning.execution");
        assert_eq!(
            changed.validate_origin(),
            if origin { refused } else { Ok(()) }
        );
    }
}

#[test]
fn a_stored_workspace_accepts_its_own_removal() {
    let lease = |operation: &str| {
        let kind = MajorOpKind::RemoveWorkspace;
        ActiveOpLease::successor(None, operation.into(), kind, "member".into(), 0).unwrap()
    };
    let mut removing = workspace();
    assert!(!removing.has_valid_removal_lease(&lease("workspace:space:remove:7")));
    removing.status = WorkspaceStatus::Removing;
    assert!(removing.has_valid_removal_lease(&lease("workspace:space:remove:7")));
    assert!(!removing.has_valid_removal_lease(&lease("workspace:space:remove:8")));
    assert!(!removing.has_valid_removal_lease(&lease("workspace:sandbox:remove:7")));
}

use cma_sandbox_domain::agent::recovery::{
    is_recovery_startup, recoveries_are_linked, RecoveryLink, RecoveryStartup,
};
use cma_sandbox_domain::agent::Agent;
use cma_sandbox_domain::agent_work::AgentCleanupDebt;
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::status::WorktreeStatus;
use cma_sandbox_domain::typed_failure::TypedFailure;
use cma_sandbox_domain::worktree::naming::{has_worktree_number, is_worktree_branch};
use cma_sandbox_domain::worktree::Worktree;
use cma_sandbox_domain::worktree_recovery_records::{
    worktree_add_digest, AgentWorktreeRecovery, WorktreeAddFailureEvidence,
};
use cma_sandbox_domain::SandboxModelError;
use cma_sandbox_domain::{
    is_indeterminate_checkout, is_numbered_checkout_failure, recovery_startup_id,
};
use cma_types::{AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId};
use serde_json::json;

const NOW: &str = "2026-01-02T03:04:05Z";
type Change = (&'static str, fn(&mut AgentWorktreeRecovery));

fn worktree(number: usize) -> Worktree {
    Worktree {
        id: WorktreeId(format!("worktree-{number}")),
        workspace_id: WorkspaceId("workspace".into()),
        sandbox_id: SandboxId("sandbox".into()),
        owner: SubjectId("owner".into()),
        name: format!("wt-{number}"),
        path: format!("/home/cma/space/.worktrees/wt-{number}"),
        branch: format!("cma/wt-{number}"),
        base_commit: "b".repeat(40),
        status: WorktreeStatus::Failed,
        agent_id: Some(AgentId("agent".into())),
        revision: 1,
    }
}

fn debt(tree: &Worktree) -> WorktreeAddFailureEvidence {
    let add = AgentCleanupDebt::worktree(
        format!("worktree:space:{}:add:v1", tree.name),
        worktree_add_digest("space", tree),
    );
    WorktreeAddFailureEvidence::from_debt(&add).unwrap()
}

/// The recovery from Worktree `number` to the next one.
fn recovery(number: usize) -> AgentWorktreeRecovery {
    let original = worktree(number);
    AgentWorktreeRecovery {
        operation_id: format!("recover-{number}"),
        requested_by: SubjectId("owner".into()),
        admitted_at: NOW.into(),
        original_cleanup_debt: debt(&original),
        original_worktree: original,
        original_failure: failure("runtime_mutation_outcome_unknown: lost"),
        original_agent_revision: number as u64,
        original_log_sequence: 1,
        original_next_fence: number as u64,
        successor_worktree_id: worktree(number + 1).id,
    }
}

/// An Agent that recovered `count` times.
fn agent(count: usize) -> Agent {
    let mut agent: Agent = serde_json::from_value(json!({
        "id": "agent", "worktree_id": format!("worktree-{}", count + 1),
        "workspace_id": "workspace", "sandbox_id": "sandbox", "owner": "owner",
        "creation_key": "creation-1", "creation_fingerprint": "a".repeat(64),
        "profile": {
            "id": "profile", "revision": 1, "digest": "c".repeat(64),
            "content": cma_sandbox_domain::profiles::AgentProfileContent {
                isolated_agent: false,
                model: None,
                thinking_effort: cma_sandbox_domain::profiles::ThinkingEffort::High,
                permission_level: cma_sandbox_domain::profiles::PermissionLevel::Guarded,
                skills: vec![],
                system_prompt: String::new(),
            },
        },
        "status": "starting", "conversation": {"last_seq": 1},
        "work": cma_sandbox_domain::agent_work::AgentWorkState::settled(NOW.into()),
        "created_at": NOW, "updated_at": NOW, "origin": {"type": "manual"},
        "revision": count + 1,
    }))
    .unwrap();
    agent.work.next_fence = count as u64 + 1;
    agent.work.worktree_recoveries = (1..=count).map(recovery).collect();
    agent
}

fn failure(detail: &str) -> TypedFailure {
    TypedFailure {
        class: "agent_runtime_rejected".into(),
        detail: detail.into(),
    }
}

fn refused() -> Result<(), SandboxModelError> {
    Err(SandboxModelError::InvalidValue {
        field: "agent.work.worktree_recoveries",
    })
}

#[test]
fn a_worktree_name_carries_a_positive_number() {
    for name in [
        "wt-1",
        "wt-01",
        "wt-+1",
        "wt-+007",
        "wt-18446744073709551615",
    ] {
        assert!(has_worktree_number(name), "{name}");
    }
    for name in [
        "",
        "wt",
        "wt-",
        "wt-+",
        "wt-0",
        "wt-+0",
        "wt-000",
        "wt--1",
        "wt-++1",
        "wt-1+",
        "wt- 1",
        "wt-1 ",
        "wt-1a",
        "wt-١",
        "Wt-1",
        "xwt-1",
        "wt-18446744073709551616",
        "wt-184467440737095516150",
        "wt-99999999999999999999",
    ] {
        assert!(!has_worktree_number(name), "{name}");
    }
    // The rule reads every name like the number parser of the standard library.
    let parts = [
        "",
        "wt-",
        "+",
        "-",
        "0",
        "1",
        "9",
        "18446744073709551615",
        "a",
        " ",
        "é",
    ];
    for a in parts {
        for b in parts {
            for c in parts {
                for d in parts {
                    let name = format!("{a}{b}{c}{d}");
                    let number = name.strip_prefix("wt-").and_then(|n| n.parse::<u64>().ok());
                    assert_eq!(
                        has_worktree_number(&name),
                        number.is_some_and(|n| n > 0),
                        "{name}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_branch_repeats_the_worktree_name() {
    for (branch, name) in [("cma/wt-1", "wt-1"), ("cma/", ""), ("cma/é", "é")] {
        assert!(is_worktree_branch(branch, name));
    }
    for (branch, name) in [
        ("cma/wt-1", "wt-2"),
        ("cma/wt-1", "wt-10"),
        ("cma/wt-10", "wt-1"),
        ("wt-1", "wt-1"),
        ("cma/cma/wt-1", "wt-1"),
        ("Cma/wt-1", "wt-1"),
        ("cma", ""),
        ("", ""),
    ] {
        assert!(!is_worktree_branch(branch, name), "{branch} {name}");
    }
}

#[test]
fn only_two_exact_codes_leave_a_checkout_open() {
    for (detail, open, numbered) in [
        ("runtime_mutation_outcome_unknown: lost", true, false),
        ("runtime_mutation_outcome_unknown: ", true, false),
        ("agent_worktree_checkout_retained: kept", true, true),
        ("agent_worktree_checkout_retained: ", true, true),
        ("agent_worktree_checkout_retained:", false, false),
        ("runtime_mutation_outcome_unknown", false, false),
        (" runtime_mutation_outcome_unknown: lost", false, false),
        ("Agent_worktree_checkout_retained: kept", false, false),
        ("", false, false),
    ] {
        let mut failure = failure(detail);
        assert_eq!(is_indeterminate_checkout(&failure), open, "{detail}");
        assert_eq!(is_numbered_checkout_failure(&failure), numbered, "{detail}");
        for class in ["agent_runtime_rejected ", "agent_runtime", ""] {
            failure.class = class.into();
            assert!(!is_indeterminate_checkout(&failure));
            assert!(!is_numbered_checkout_failure(&failure));
        }
    }
}

#[test]
fn a_recovery_keeps_its_failed_worktree_and_evidence() {
    let faults: [Change; 26] = [
        ("operation", |kept| kept.operation_id = "recover 1".into()),
        ("no operation", |kept| kept.operation_id.clear()),
        ("time", |kept| kept.admitted_at = "yesterday".into()),
        ("requester", |kept| {
            kept.requested_by = SubjectId(String::new())
        }),
        ("workspace", |kept| {
            kept.original_worktree.workspace_id = WorkspaceId("other".into())
        }),
        ("sandbox", |kept| {
            kept.original_worktree.sandbox_id = SandboxId("other".into())
        }),
        ("owner", |kept| {
            kept.original_worktree.owner = SubjectId("other".into())
        }),
        ("no agent", |kept| kept.original_worktree.agent_id = None),
        ("agent", |kept| {
            kept.original_worktree.agent_id = Some(AgentId("other".into()))
        }),
        ("ready", |kept| {
            kept.original_worktree.status = WorktreeStatus::Ready
        }),
        ("removed", |kept| {
            kept.original_worktree.status = WorktreeStatus::Removed
        }),
        ("worktree revision", |kept| {
            kept.original_worktree.revision = 0
        }),
        ("branch", |kept| {
            kept.original_worktree.branch = "cma/wt-9".into()
        }),
        ("base commit", |kept| {
            kept.original_worktree.base_commit.clear();
            kept.original_cleanup_debt = debt(&kept.original_worktree);
        }),
        ("name", |kept| {
            kept.original_worktree.name = "main".into();
            kept.original_worktree.branch = "cma/main".into();
            kept.original_worktree.path = "/home/cma/space/.worktrees/main".into();
            kept.original_cleanup_debt = debt(&kept.original_worktree);
        }),
        ("failure class", |kept| {
            kept.original_failure.class = "failed".into()
        }),
        ("failure detail", |kept| {
            kept.original_failure.detail = "failed".into()
        }),
        ("path", |kept| {
            kept.original_worktree.path = "/tmp/wt-1".into()
        }),
        ("debt operation", |kept| {
            kept.original_cleanup_debt.operation_id.push('x')
        }),
        ("debt digest", |kept| {
            kept.original_cleanup_debt.request_sha256 = "a".repeat(64)
        }),
        ("no agent revision", |kept| kept.original_agent_revision = 0),
        ("agent revision", |kept| kept.original_agent_revision = 2),
        ("log", |kept| kept.original_log_sequence = 2),
        ("no fence", |kept| kept.original_next_fence = 0),
        ("fence", |kept| kept.original_next_fence = 2),
        ("same worktree", |kept| {
            kept.original_worktree.id = WorktreeId("worktree-2".into())
        }),
    ];
    assert_eq!(agent(1).validate_worktree_recoveries(), Ok(()));
    for (label, change) in faults {
        let mut agent = agent(1);
        change(&mut agent.work.worktree_recoveries[0]);
        assert_eq!(agent.validate_worktree_recoveries(), refused(), "{label}");
    }
    // The same operation and the same log row may name an empty log.
    let mut first = agent(1);
    first.work.worktree_recoveries[0].original_log_sequence = 0;
    assert_eq!(first.validate_worktree_recoveries(), Ok(()));
}

#[test]
fn recoveries_form_one_chain_to_the_current_worktree() {
    for count in [0, 1, 2, 3, 63, 64] {
        assert_eq!(
            agent(count).validate_worktree_recoveries(),
            Ok(()),
            "{count}"
        );
    }
    for count in [65, 66, 300] {
        assert_eq!(
            agent(count).validate_worktree_recoveries(),
            refused(),
            "{count}"
        );
    }
    let mut moved = agent(2);
    moved.worktree_id = WorktreeId("worktree-2".into());
    assert_eq!(moved.validate_worktree_recoveries(), refused());
    let mut repeated = agent(3);
    repeated.work.worktree_recoveries[2].operation_id = "recover-1".into();
    assert_eq!(repeated.validate_worktree_recoveries(), refused());
    let mut unlinked = agent(3);
    unlinked.work.worktree_recoveries.remove(1);
    assert_eq!(unlinked.validate_worktree_recoveries(), refused());
    let mut returned = agent(3);
    returned.work.worktree_recoveries[2].successor_worktree_id = WorktreeId("worktree-1".into());
    returned.worktree_id = WorktreeId("worktree-1".into());
    assert_eq!(returned.validate_worktree_recoveries(), refused());

    let link = |operation, original, successor| RecoveryLink {
        kept: true,
        operation,
        original,
        successor,
    };
    assert!(recoveries_are_linked(&[], "any"));
    assert!(recoveries_are_linked(
        &[link("a", "1", "2"), link("b", "2", "3")],
        "3"
    ));
    assert!(!recoveries_are_linked(&[link("a", "1", "1")], "1"));
    let broken = RecoveryLink {
        kept: false,
        ..link("a", "1", "2")
    };
    assert!(!recoveries_are_linked(&[broken], "2"));
    assert!(!recoveries_are_linked(
        &[link("a", "1", "2"), link("b", "1", "3")],
        "3"
    ));
}

#[test]
fn only_the_last_recovery_owns_its_startup() {
    let agent = agent(2);
    let last = recovery_startup_id(&agent, &SubjectId("owner".into()), "recover-2");
    let first = recovery_startup_id(&agent, &SubjectId("owner".into()), "recover-1");
    let other = recovery_startup_id(&agent, &SubjectId("other".into()), "recover-2");
    assert!(agent.matches_worktree_recovery_startup(&last, 3));
    assert!(!agent.matches_worktree_recovery_startup(&last, 2));
    for operation in [first.as_str(), other.as_str(), "recover-2", ""] {
        assert!(!agent.matches_worktree_recovery_startup(operation, 3));
    }
    let mut moved = agent.clone();
    moved.worktree_id = WorktreeId("worktree-2".into());
    assert!(!moved.matches_worktree_recovery_startup(&last, 3));
    let mut none = agent;
    none.work.worktree_recoveries.clear();
    assert!(!none.matches_worktree_recovery_startup(&last, 3));
    let startup = RecoveryStartup {
        operation: "own",
        successor: "tree",
        current: "tree",
        admitted_fence: 2,
    };
    assert!(is_recovery_startup(Some(startup), u64::MAX, "own"));
    assert!(!is_recovery_startup(None, u64::MAX, "own"));
}

#[test]
fn only_an_agent_start_leases_the_recovery() {
    let agent = agent(2);
    let last = recovery_startup_id(&agent, &SubjectId("owner".into()), "recover-2");
    let lease = |kind: &str, operation: &str, fence: u64, admitted: Option<u64>| -> ActiveOpLease {
        let mut lease = json!({
            "op_id": operation, "op_kind": kind, "op_fence": fence, "owner_member": "worker",
            "lease_until_ms": 1, "deadline_at_ms": 2, "phase": "executing",
        });
        if let Some(admitted) = admitted {
            lease["admitted_fence"] = json!(admitted);
        }
        serde_json::from_value(lease).unwrap()
    };
    let start = lease("start_agent", &last, 3, None);
    assert_eq!(start.op_kind, MajorOpKind::StartAgent);
    assert!(agent.is_worktree_recovery_startup(&start));
    // A takeover keeps the fence of the first admission.
    assert!(agent.is_worktree_recovery_startup(&lease("start_agent", &last, 9, Some(3))));
    assert!(!agent.is_worktree_recovery_startup(&lease("start_agent", &last, 9, Some(2))));
    assert!(!agent.is_worktree_recovery_startup(&lease("start_agent", &last, 2, None)));
    assert!(!agent.is_worktree_recovery_startup(&lease("start_agent", "recover-2", 3, None)));
    for kind in [
        "restart_agent",
        "stop_agent",
        "delete_agent",
        "turn",
        "create_workspace",
    ] {
        assert!(
            !agent.is_worktree_recovery_startup(&lease(kind, &last, 3, None)),
            "{kind}"
        );
    }
}

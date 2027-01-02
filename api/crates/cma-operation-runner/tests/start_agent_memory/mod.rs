use cma_operation_runner::fenced_timeout::start_agent_memory::*;
use cma_operation_runner::fenced_timeout::start_agent_rules::{
    MemoryStartupCheckout, MemoryStartupLease,
};
use cma_operation_runner::ownership::OwnerIdentity;
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus, WorktreeStatus};

#[test]
fn memory_startup_hierarchy_checks_checkout_and_all_parent_links() {
    let accepts =
        |sandbox_status, runtime, workspace_sandbox, worktree_workspace, agent, base, commit| {
            memory_startup_hierarchy_matches(
                "agent",
                "owner",
                WorktreeStatus::Creating,
                MemoryStartupSandbox {
                    id: "sandbox",
                    owner: "owner",
                    status: sandbox_status,
                    runtime,
                },
                MemoryStartupWorkspace {
                    id: "workspace",
                    owner: "owner",
                    sandbox: workspace_sandbox,
                    status: WorkspaceStatus::Ready,
                    commit,
                },
                MemoryStartupWorktree {
                    owner: "owner",
                    sandbox: "sandbox",
                    workspace: worktree_workspace,
                    agent,
                    status: WorktreeStatus::Creating,
                    base,
                },
            )
        };
    use SandboxStatus::{Active, Paused};
    let live = Some(7u64);
    let agent = Some("agent");
    let commit = Some("base");
    assert!(accepts(
        Active,
        live,
        "sandbox",
        "workspace",
        agent,
        "",
        commit
    ));
    assert!(accepts(
        Active,
        live,
        "sandbox",
        "workspace",
        agent,
        "base",
        commit
    ));
    assert!(!accepts(
        Active,
        live,
        "sandbox",
        "workspace",
        agent,
        "different",
        commit
    ));
    assert!(!accepts(
        Active,
        live,
        "different",
        "workspace",
        agent,
        "",
        commit
    ));
    assert!(!accepts(
        Active,
        live,
        "sandbox",
        "different",
        agent,
        "",
        commit
    ));
    assert!(!accepts(
        Active,
        live,
        "sandbox",
        "workspace",
        None,
        "",
        commit
    ));
    assert!(!accepts(
        Active,
        live,
        "sandbox",
        "workspace",
        agent,
        "",
        None
    ));
    assert!(!accepts(
        Active,
        None,
        "sandbox",
        "workspace",
        agent,
        "",
        commit
    ));
    assert!(!accepts(
        Paused,
        live,
        "sandbox",
        "workspace",
        agent,
        "",
        commit
    ));
}

#[test]
fn memory_startup_samples_liveness_only_for_the_exact_receiver() {
    use MemoryStartupReceiver::*;
    let receiver = OwnerIdentity {
        agent_id: "agent",
        instance_id: "member",
        epoch: 7,
        protocol: 1,
    };
    let decide = |receiver, live| memory_startup_receiver("agent", "member", 1, receiver, live);
    assert_eq!(decide(None, Some(false)), Unowned);
    assert_eq!(decide(Some(receiver), None), ReadCurrent);
    assert_eq!(decide(Some(receiver), Some(false)), Refuse);
    assert_eq!(decide(Some(receiver), Some(true)), Current(7));
    for foreign in [
        OwnerIdentity {
            agent_id: "different",
            ..receiver
        },
        OwnerIdentity {
            instance_id: "different",
            ..receiver
        },
        OwnerIdentity {
            epoch: 0,
            ..receiver
        },
        OwnerIdentity {
            protocol: 2,
            ..receiver
        },
    ] {
        assert_eq!(decide(Some(foreign), None), Refuse);
        assert_eq!(decide(Some(foreign), Some(true)), Refuse);
    }
}

#[test]
fn memory_ready_checks_parents_logs_event_and_optional_command_in_order() {
    use MemoryReadyReadStep::*;
    assert_eq!(
        memory_ready_read_step(false, None, None, None, None),
        Answer(false)
    );
    assert_eq!(
        memory_ready_read_step(true, None, Some(false), None, None),
        Parents
    );
    assert_eq!(
        memory_ready_read_step(true, Some(true), None, None, None),
        Logs
    );
    assert_eq!(
        memory_ready_read_step(true, Some(true), Some(false), None, None),
        Answer(false)
    );
    assert_eq!(
        memory_ready_read_step(true, Some(true), Some(true), None, None),
        Event
    );
    assert_eq!(
        memory_ready_read_step(true, Some(true), Some(true), Some(true), None),
        Command
    );
    assert_eq!(
        memory_ready_read_step(true, Some(true), Some(true), Some(true), Some(true)),
        Answer(true)
    );
}

#[test]
fn memory_ready_record_comparisons_use_both_logs_the_event_and_original_command() {
    let logs = [&7u64, &8u64];
    assert!(memory_ready_logs_match(
        logs,
        Some((Some(&7), Some(&8))),
        PartialEq::eq
    ));
    for observed in [
        None,
        Some((None, Some(&8))),
        Some((Some(&7), None)),
        Some((Some(&8), Some(&7))),
    ] {
        assert!(!memory_ready_logs_match(logs, observed, PartialEq::eq));
    }
    assert!(memory_ready_event_matches(
        &7,
        Some(&[8, 7, 9]),
        PartialEq::eq
    ));
    assert!(!memory_ready_event_matches(
        &7,
        Some(&[8, 9]),
        PartialEq::eq
    ));
    assert!(!memory_ready_event_matches(&7, None, PartialEq::eq));
    assert!(memory_ready_command_matches::<u64, _>(
        1,
        None,
        PartialEq::eq
    ));
    assert!(memory_ready_command_matches(
        1,
        Some((Some(1), &7, Some(&7))),
        PartialEq::eq
    ));
    for original in [
        Some((None, &7, Some(&7))),
        Some((Some(2), &7, Some(&7))),
        Some((Some(1), &7, Some(&8))),
        Some((Some(1), &7, None)),
    ] {
        assert!(!memory_ready_command_matches(1, original, PartialEq::eq));
    }
    assert!(memory_startup_current_agent_matches(
        &7,
        Some(&7),
        None,
        None,
        PartialEq::eq
    ));
    assert!(!memory_startup_current_agent_matches(
        &7,
        Some(&8),
        None,
        None,
        PartialEq::eq
    ));
    assert!(!memory_startup_current_agent_matches(
        &7,
        Some(&7),
        Some(1),
        None,
        PartialEq::eq
    ));
    assert!(!memory_startup_current_agent_matches(
        &7,
        Some(&7),
        None,
        Some(1),
        PartialEq::eq
    ));
}

#[test]
fn memory_startup_claim_selects_exact_write_only_after_the_lease_and_checkout() {
    use MemoryStartupClaimStep::*;
    let lease = ActiveOpLease::successor(
        None,
        "op".into(),
        MajorOpKind::StartAgent,
        "member".into(),
        9,
    )
    .unwrap();
    let make = |built_lease, checkout| MemoryStartupClaimFacts {
        placed: true,
        agent: Some(Some("agent")),
        receiver: Some(Some(Some(7))),
        due: Some(true),
        parents: Some(Some("parents")),
        journal: Some(Some("journal")),
        lease_choice: Some(MemoryStartupLease::Reacquire(&lease)),
        built_lease,
        checkout,
    };
    assert!(matches!(
        memory_startup_claim_step(make(None, Some(MemoryStartupCheckout::Retained))),
        BuildLease(_)
    ));
    assert!(matches!(
        memory_startup_claim_step(make(Some(None), Some(MemoryStartupCheckout::Retained))),
        Conflict
    ));
    assert!(matches!(
        memory_startup_claim_step(make(Some(Some(&lease)), None)),
        ReadCheckout
    ));
    assert!(matches!(
        memory_startup_claim_step(make(
            Some(Some(&lease)),
            Some(MemoryStartupCheckout::Exhausted)
        )),
        Conflict
    ));
    let checkout = MemoryStartupCheckout::Materialize {
        base: "base",
        revision: 17,
    };
    let Write(selected, emitted) =
        memory_startup_claim_step(make(Some(Some(&lease)), Some(checkout)))
    else {
        panic!("complete claim must write");
    };
    assert!(std::ptr::eq(selected, &lease));
    assert_eq!(emitted, checkout);
}

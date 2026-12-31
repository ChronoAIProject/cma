use cma_core_store::agent_log_segments::startup_failure::claim_rules::*;
use cma_operation_runner::receiver::{ReceiverClaim, ReceiverQuiescence, ReceiverResource};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    status::AgentStatus,
};

fn lease(kind: MajorOpKind, admitted_at_ms: i64) -> ActiveOpLease {
    ActiveOpLease::successor(None, "start".into(), kind, "member".into(), admitted_at_ms).unwrap()
}

/// One claim with its operation. Each case changes one fact of it.
struct Case {
    leases: (ActiveOpLease, ActiveOpLease),
    agent: [&'static str; 4],
    status: AgentStatus,
    parents: [&'static str; 3],
    worktree_agent: Option<&'static str>,
    runtime: Option<(&'static str, Option<&'static str>, Option<u64>)>,
    receiver: Option<u64>,
    context: (&'static str, ReceiverResource<'static>, u64, u64),
    target: ReceiverQuiescence<'static>,
}

fn claim() -> Case {
    Case {
        leases: (
            lease(MajorOpKind::StartAgent, 10),
            lease(MajorOpKind::StartAgent, 10),
        ),
        agent: ["agent", "sandbox", "workspace", "worktree"],
        status: AgentStatus::Starting,
        parents: ["sandbox", "workspace", "worktree"],
        worktree_agent: Some("agent"),
        runtime: Some(("runtime", Some("boot"), Some(2))),
        receiver: Some(4),
        context: ("sandbox", ReceiverResource::Agent("agent"), 4, 2),
        target: slot("runtime", "boot", "agent", 1),
    }
}

fn slot(
    runtime: &'static str,
    boot: &'static str,
    slot: &'static str,
    fence: u64,
) -> ReceiverQuiescence<'static> {
    ReceiverQuiescence::AgentSlot {
        runtime,
        boot,
        slot,
        fence,
    }
}

fn matches(case: &Case) -> bool {
    startup_claim_matches(
        (&case.leases.0, &case.leases.1),
        &ClaimedAgent {
            id: case.agent[0],
            status: case.status,
            sandbox: case.agent[1],
            workspace: case.agent[2],
            worktree: case.agent[3],
        },
        &ClaimedParents {
            sandbox: case.parents[0],
            workspace: case.parents[1],
            worktree: case.parents[2],
            worktree_agent: case.worktree_agent,
        },
        case.runtime.map(|(id, boot, generation)| ClaimedRuntime {
            id,
            boot,
            generation,
        }),
        case.receiver,
        &ReceiverClaim {
            sandbox: case.context.0,
            resource: case.context.1,
            target: case.target,
            lease: &case.leases.1,
            epoch: case.context.2,
            generation: case.context.3,
            attempt: 1,
        },
        |claimed, held| claimed == held,
    )
}

#[test]
fn every_fact_of_the_claim_must_match() {
    assert!(matches(&claim()));
    let changes: [(&str, fn(&mut Case)); 27] = [
        ("a renewed lease", |c| {
            c.leases.1 = lease(MajorOpKind::StartAgent, 11)
        }),
        ("another operation", |c| {
            c.leases = (
                lease(MajorOpKind::StopAgent, 10),
                lease(MajorOpKind::StopAgent, 10),
            )
        }),
        ("a ready Agent", |c| c.status = AgentStatus::Ready),
        ("a failed Agent", |c| c.status = AgentStatus::Failed),
        ("no receiver", |c| c.receiver = None),
        ("another receiver", |c| c.receiver = Some(5)),
        ("another receiver of the operation", |c| c.context.2 = 5),
        ("another Sandbox of the operation", |c| {
            c.context.0 = "other"
        }),
        ("another Sandbox of the Agent", |c| c.agent[1] = "other"),
        ("another Sandbox of the claim", |c| c.parents[0] = "other"),
        ("another Workspace of the Agent", |c| c.agent[2] = "other"),
        ("another Worktree of the Agent", |c| c.agent[3] = "other"),
        ("a Worktree of another Agent", |c| {
            c.worktree_agent = Some("other")
        }),
        ("a Worktree without an Agent", |c| c.worktree_agent = None),
        ("another Agent of the operation", |c| {
            c.context.1 = ReceiverResource::Agent("other")
        }),
        ("a Workspace operation", |c| {
            c.context.1 = ReceiverResource::Workspace("agent")
        }),
        ("a Sandbox operation", |c| {
            c.context.1 = ReceiverResource::Sandbox
        }),
        ("no runtime", |c| c.runtime = None),
        ("another generation", |c| {
            c.runtime = Some(("runtime", Some("boot"), Some(3)))
        }),
        ("no generation", |c| {
            c.runtime = Some(("runtime", Some("boot"), None))
        }),
        ("another generation of the operation", |c| c.context.3 = 3),
        ("another runtime", |c| {
            c.target = slot("other", "boot", "agent", 1)
        }),
        ("another boot", |c| {
            c.target = slot("runtime", "other", "agent", 1)
        }),
        ("no boot", |c| c.runtime = Some(("runtime", None, Some(2)))),
        ("the slot of another Agent", |c| {
            c.target = slot("runtime", "boot", "other", 1)
        }),
        ("another fence", |c| {
            c.target = slot("runtime", "boot", "agent", 2)
        }),
        ("an allocation", |c| {
            c.target = ReceiverQuiescence::Allocation {
                id: "agent",
                claim: None,
                controller: None,
            }
        }),
    ];
    for (what, change) in changes {
        let mut case = claim();
        change(&mut case);
        assert!(!matches(&case), "{what} was accepted");
    }
}

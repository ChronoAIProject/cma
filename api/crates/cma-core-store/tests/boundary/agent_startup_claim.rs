use super::{
    agent_log_legacy_proof::UnansweredStore,
    agent_startup_projection::StartedStore,
    scripted_server::{accepted, server},
    startup_open_codec::claim as stored_claim,
};
use cma_core_store::{
    agent_commands::ApplyError as CommandApplyError,
    agent_log_segments::{
        startup_failure::{
            claim::{StartupCommandWitness, StartupCustody, StartupHierarchy, StartupStore},
            claim_rules::*,
        },
        transaction_scope::TransactionScope,
        TransactionLogError,
    },
    agent_log_storage::summary::LogSummary,
    guarded::GuardedWriteError,
    sandbox_storage::{event_append::EventAppendError, sandbox_records::SandboxRowSchema},
};
use cma_operation_runner::{
    fenced_timeout::{OperationContext, OperationResource, QuiescenceTarget},
    receiver::{ReceiverClaim, ReceiverQuiescence, ReceiverResource},
};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    status::AgentStatus,
    OpExecPhase,
};
use layer2_core::{
    profiles::SkillRef,
    sandbox::{
        agent_io::{AdmissionReceipt, CommandFailure, TriggerFirstMessageBinding},
        store::{AgentStartupClaim, SandboxStoreError},
        Agent, AgentLogEntry, ResolvedAgentSkill, Sandbox, SandboxEvent, SandboxEventKind,
    },
    AgentId, SandboxId,
};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};
use std::{cell::Cell, sync::Mutex};

fn lease(kind: MajorOpKind, admitted_at_ms: i64) -> ActiveOpLease {
    ActiveOpLease::successor(None, "start".into(), kind, "member".into(), admitted_at_ms).unwrap()
}

/// Give a lease the fence that admitted its operation. Only a takeover or its stored form sets it.
pub(super) fn admitted(lease: &mut ActiveOpLease, fence: Option<u64>) {
    let mut stored = serde_json::to_value(&*lease).unwrap();
    stored["admitted_fence"] = fence.into();
    *lease = serde_json::from_value(stored).unwrap();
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

/// The claim of the fixture with the operation that rolls it back.
pub(super) fn operation() -> (AgentStartupClaim, OperationContext) {
    let mut claim = stored_claim();
    claim.agent.status = AgentStatus::Starting;
    claim.receiver_epoch = Some(4);
    claim.sandbox_fence = Some(6);
    let mut lease = claim.lease.clone();
    lease.phase = OpExecPhase::FencingRollback;
    let runtime = claim.sandbox.runtime.clone().unwrap();
    let context = OperationContext {
        sandbox_id: claim.sandbox.id.clone(),
        resource: OperationResource::Agent(claim.agent.id.to_string()),
        owner_epoch: 4,
        runtime_generation: 12,
        attempt: 1,
        quiescence_target: QuiescenceTarget::AgentSlot {
            runtime_id: runtime.runtime_id,
            boot_id: runtime.boot_id.unwrap(),
            slot: claim.agent.id.to_string(),
            authority_fence: lease.op_fence,
        },
        lease,
    };
    (claim, context)
}

#[test]
fn only_the_running_operation_holds_its_startup() {
    let (yes, no) = (|| true, || false);
    let running = OpExecPhase::Executing;
    assert!(hold_admitted(running, yes, yes, yes));
    assert!(!hold_admitted(OpExecPhase::FencingRollback, yes, yes, yes));
    assert!(!hold_admitted(running, no, yes, yes));
    assert!(!hold_admitted(running, yes, no, yes));
    assert!(!hold_admitted(running, yes, yes, no));
}

#[test]
fn a_stored_claim_belongs_to_its_own_rollback() {
    let (claim, context) = operation();
    let matches = |claim: &AgentStartupClaim, phase| {
        StartupCustody {
            claim,
            context: &context,
            scope_is_current: &|| panic!("the claim does not ask for the scope"),
        }
        .matches_claim_in_phase(phase)
    };
    assert!(matches(&claim, OpExecPhase::FencingRollback));
    assert!(!matches(&claim, OpExecPhase::Executing));
    let current = || true;
    let custody = StartupCustody {
        claim: &claim,
        context: &context,
        scope_is_current: &current,
    };
    assert!(custody.matches_claim());
    let changes: [fn(&mut AgentStartupClaim); 7] = [
        |claim| claim.agent.status = AgentStatus::Ready,
        |claim| claim.agent.worktree_id.0 = "other".into(),
        |claim| claim.agent.workspace_id.0 = "other".into(),
        |claim| claim.worktree.agent_id = None,
        |claim| claim.sandbox.runtime = None,
        |claim| claim.sandbox.runtime.as_mut().unwrap().boot_id = None,
        |claim| claim.lease.owner_member = "other".into(),
    ];
    for change in changes {
        let mut claim = claim.clone();
        change(&mut claim);
        assert!(!matches(&claim, OpExecPhase::FencingRollback));
    }
}

#[test]
fn a_claim_filter_waits_for_the_clock_of_its_phase() {
    assert_eq!(
        lease_clock(OpExecPhase::Executing),
        LeaseClock::LiveBeforeDeadline
    );
    assert_eq!(lease_clock(OpExecPhase::FencingRollback), LeaseClock::Live);
    let (claim, mut context) = operation();
    let live = doc! {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]};
    let before_deadline = doc! {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]};
    let expected = |phase: &str, origin: Bson, clock: Vec<_>| {
        doc! {
            "_id": "agt_fixture", "owner": "owner", "status": "starting",
            "sandbox_id": "sbx_lifecycle", "workspace_id": "wks_fixture", "worktree_id": "wkt_fixture",
            "op_lease.op_id": "start-test", "op_lease.op_kind": "start_agent", "op_lease.op_fence": 1_i64,
            "op_lease.admitted_fence": origin, "op_lease.owner_member": "holder", "op_lease.phase": phase,
            "op_lease.deadline_at_ms": claim.lease.deadline_at_ms, "startup_receiver_epoch": 4_i64,
            "$expr": {"$and": clock},
        }
    };
    let filters = |context: &OperationContext| {
        let current = || true;
        let custody = StartupCustody {
            claim: &claim,
            context,
            scope_is_current: &current,
        };
        (
            custody.lease_filter().unwrap(),
            custody.live_filter().unwrap(),
        )
    };
    admitted(&mut context.lease, None);
    let absent = Bson::Document(doc! {"$exists": false});
    let (lease, mut filter) = filters(&context);
    let expected_lease = expected("fencing_rollback", absent.clone(), vec![live.clone()]);
    assert_eq!(lease, expected_lease);
    // The live filter adds only the revision.
    let Some(Bson::Array(revision)) = filter.remove("$and") else {
        panic!("no revision condition")
    };
    assert_eq!(filter, lease);
    let revision = revision[0].as_document().unwrap();
    assert_eq!(revision.get_array("$or").unwrap().len(), 2);

    admitted(&mut context.lease, Some(1));
    context.lease.phase = OpExecPhase::Executing;
    assert_eq!(
        filters(&context).0,
        expected("executing", Bson::Int64(1), vec![live, before_deadline])
    );
}

#[test]
fn a_startup_writes_only_below_its_claimed_parents() {
    let parents = |facts: [u64; 6]| {
        let admitted = |held: &[u64; 6], claimed: &[u64; 6], current: &dyn Fn() -> bool| {
            let equal = |held: &u64, claimed: &u64| held == claimed;
            let same = (equal, equal, equal, equal);
            parents_admit(&rows(held), &rows(claimed), same, current)
        };
        let asked = Cell::new(false);
        let current = || {
            asked.set(true);
            true
        };
        let kept = admitted(&facts, &[1, 2, 3, 4, 5, 6], &current);
        assert_eq!(kept, asked.get(), "the scope is asked last");
        assert!(!admitted(&facts, &[1, 2, 3, 4, 5, 6], &|| false));
        kept
    };
    assert!(parents([1, 2, 3, 4, 5, 6]));
    for changed in 0..6 {
        let mut facts = [1, 2, 3, 4, 5, 6];
        facts[changed] = 9;
        assert!(!parents(facts), "changed fact {changed}");
    }
}

fn rows(facts: &[u64; 6]) -> StartupParents<'_, u64, u64, u64, u64> {
    StartupParents {
        sandbox_fence: Some(facts[0]),
        workspace_fence: Some(facts[1]),
        runtime: &facts[2],
        home: &facts[3],
        workspace: &facts[4],
        worktree: &facts[5],
    }
}

/// The parents that the application would read, and the step that it refuses.
static PARENTS: Mutex<Option<StartupHierarchy>> = Mutex::new(None);
static REFUSED: Mutex<&str> = Mutex::new("");
/// The durable first command that the application would read, and the one that it failed.
pub(super) static COMMAND: Mutex<Option<StartupCommandWitness>> = Mutex::new(None);
pub(super) static FAILED: Mutex<Option<(u64, AdmissionReceipt, Option<String>)>> = Mutex::new(None);

impl StartupStore for UnansweredStore {
    const SETTLED_OPERATION: &'static str = "settled";
    const SANDBOX_ROWS: SandboxRowSchema = StartedStore::SANDBOX_ROWS;

    fn check_skill_selection(_: &[SkillRef], _: &[ResolvedAgentSkill]) -> Result<(), String> {
        Ok(())
    }
    fn sandboxes(&self) -> &Collection<Document> {
        unreachable!("no projection is written here")
    }
    async fn record_saved<'a>(
        &'a self,
        _: &'a mut ClientSession,
        _: &'a Sandbox,
        _: u64,
    ) -> Result<(), EventAppendError> {
        unreachable!("no projection is written here")
    }
    async fn found_hierarchy<'a>(
        &'a self,
        _: &'a Agent,
        _: &'a mut ClientSession,
    ) -> Result<Option<StartupHierarchy>, GuardedWriteError> {
        unreachable!("no refused startup is read here")
    }
    fn worktrees(&self) -> &Collection<Document> {
        unreachable!("no projection is written here")
    }
    fn sandbox_events(&self) -> &Collection<Document> {
        unreachable!("no projection is written here")
    }
    async fn complete_log<'a>(
        &'a self,
        _: &'a Agent,
        _: &'a mut ClientSession,
    ) -> Result<(LogSummary, Vec<AgentLogEntry>), TransactionLogError> {
        unreachable!("no projection is written here")
    }
    async fn append_event<'a>(
        &'a self,
        _: &'a mut ClientSession,
        _: &'a SandboxId,
        _: String,
        _: SandboxEventKind,
    ) -> Result<SandboxEvent, EventAppendError> {
        unreachable!("no projection is written here")
    }
    async fn first_message_binding<'a>(
        &'a self,
        _: &'a Agent,
        _: &'a mut ClientSession,
    ) -> Result<Option<TriggerFirstMessageBinding>, SandboxStoreError> {
        unreachable!("no projection is read here")
    }
    async fn failed_command_matches<'a>(
        &'a self,
        _: &'a mut ClientSession,
        _: &'a Document,
        _: u64,
        _: &'a AdmissionReceipt,
        _: Option<&'a str>,
        _: &'a CommandFailure,
    ) -> Result<bool, CommandApplyError> {
        unreachable!("no projection is read here")
    }
    async fn startup_hierarchy<'a>(
        &'a self,
        agent: &'a Agent,
        _: &'a mut ClientSession,
    ) -> Result<Option<StartupHierarchy>, GuardedWriteError> {
        assert_eq!(agent.id.as_str(), "agt_fixture");
        self.effect("read");
        Ok(PARENTS.lock().unwrap().take())
    }
    async fn fence_startup_receiver<'a>(
        &'a self,
        agent: &'a AgentId,
        member: &'a str,
        epoch: Option<u64>,
        _: &'a mut ClientSession,
    ) -> Result<bool, GuardedWriteError> {
        assert_eq!(
            (agent.as_str(), member, epoch),
            ("agt_fixture", "holder", Some(4))
        );
        self.effect("fence");
        Ok(*REFUSED.lock().unwrap() != "fence")
    }
    async fn pin_startup_hierarchy<'a>(
        &'a self,
        hierarchy: &'a StartupHierarchy,
        _: &'a mut ClientSession,
    ) -> Result<bool, GuardedWriteError> {
        assert_eq!(hierarchy.workspace.id.as_str(), "wks_fixture");
        self.effect("pin");
        if *REFUSED.lock().unwrap() == "damaged" {
            return Err(GuardedWriteError::Invalid("damaged".into()));
        }
        Ok(*REFUSED.lock().unwrap() != "pin")
    }
    async fn startup_command<'a>(
        &'a self,
        _: &'a Document,
        agent: &'a Agent,
        _: &'a mut ClientSession,
    ) -> Result<StartupCommandWitness, GuardedWriteError> {
        assert_eq!(agent.id.as_str(), "agt_fixture");
        Ok(COMMAND.lock().unwrap().take().expect("one read"))
    }
    async fn settle_startup_failure<'a>(
        &'a self,
        _: &'a mut ClientSession,
        fence: u64,
        command: &'a AdmissionReceipt,
        hold: Option<&'a str>,
        failure: &'a CommandFailure,
    ) -> Result<(), CommandApplyError> {
        assert_eq!(failure.at, "2026-09-05T00:00:09Z");
        *FAILED.lock().unwrap() = Some((fence, command.clone(), hold.map(str::to_owned)));
        Ok(())
    }
}

#[tokio::test]
async fn the_receiver_is_fenced_before_its_parents_are_pinned() {
    let (client, _) = server(|_, _| accepted()).await;
    let store = UnansweredStore::on(client.clone(), true);
    let mut session = client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let (claim, context) = operation();
    let held = || StartupHierarchy {
        sandbox: claim.sandbox.clone(),
        sandbox_fence: claim.sandbox_fence,
        workspace: claim.workspace.clone(),
        workspace_fence: claim.workspace_fence,
        worktree: claim.worktree.clone(),
    };
    let mut newer = held();
    newer.sandbox.revision += 1;
    let mut moved = held();
    moved.worktree.revision += 1;
    let mut fenced = held();
    fenced.sandbox_fence = Some(7);
    let all = vec!["read", "fence", "pin"];
    for (parents, current, refused, pinned, effects) in [
        (Some(held()), true, "", Ok(true), all.clone()),
        // Only the named facts of the Sandbox count, not its revision.
        (Some(newer), true, "", Ok(true), all.clone()),
        (Some(held()), true, "pin", Ok(false), all.clone()),
        (Some(held()), true, "damaged", Err(()), all),
        (
            Some(held()),
            true,
            "fence",
            Ok(false),
            vec!["read", "fence"],
        ),
        (Some(held()), false, "", Ok(false), vec!["read"]),
        (Some(moved), true, "", Ok(false), vec!["read"]),
        (Some(fenced), true, "", Ok(false), vec!["read"]),
        (None, true, "", Ok(false), vec!["read"]),
    ] {
        *PARENTS.lock().unwrap() = parents;
        *REFUSED.lock().unwrap() = refused;
        let custody = StartupCustody {
            claim: &claim,
            context: &context,
            scope_is_current: &move || current,
        };
        let seen = custody
            .pin_hierarchy(&store, &mut scope, &claim.agent)
            .await;
        assert_eq!(seen.map_err(|_| ()), pinned, "refused {refused:?}");
        assert_eq!(store.effects(), effects);
    }
}

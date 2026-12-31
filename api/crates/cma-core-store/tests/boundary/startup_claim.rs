//! A due startup is claimed by one member, below its live parents and with its receiver.
use super::{
    admission_records::Rows,
    agent_startup_lineage::command_named,
    agent_startup_projection::{starting, AgentRows},
    mongo_peer::{found, Peer},
    startup_parents::{live, read_sandbox, rows},
};
use cma_core_store::{
    agent_inspection_park::{ClaimPark, CLAIM_PROOF, FIELD},
    agent_log_segments::{
        read_observation::ReadPort, startup_failure::claim::StartupCommandWitness,
    },
    agent_worker_store::startup_claim::{rules::*, *},
    create_rollback::STARTUP_UNCLAIMED,
    guarded::{GuardedWriteError, PreemptionOutcome},
    sandbox_storage::agent_records::agent_document,
};
use layer2_core::{
    agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION},
    sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
        store::{AgentStartupClaim, SandboxStoreError},
        AgentOrigin, WorktreeStatus,
    },
    sandbox_shard_id, AgentId,
};
use mongodb::bson::{doc, serialize_to_bson, Bson, DateTime, Document};
use std::sync::{Mutex, OnceLock};

const DUE: &str = "2026-09-05T00:30:01Z";
const NOW_MS: i64 = 5_000;

/// The steps of the application in the order of their calls.
struct Application {
    /// Whether the first command still waits, when there is one.
    pending: Option<bool>,
    park: fn() -> ClaimPark,
    calls: Mutex<Vec<&'static str>>,
}

impl Application {
    fn new() -> Self {
        Self {
            pending: None,
            park: || panic!("this application parks no Agent"),
            calls: Mutex::default(),
        }
    }

    fn called(&self, step: &'static str) {
        self.calls.lock().unwrap().push(step);
    }
}

const STEPS: StartupClaimSteps<Application> = StartupClaimSteps {
    read_agent: <AgentRows as ReadPort>::read_agent,
    read_sandbox,
    members: "members",
    ended_member: || doc! {"ended": true},
    first_command: |application, _, _, _| {
        application.called("first command");
        let receipt = application.pending.map(|_| command_named("command-first"));
        let witness = StartupCommandWitness {
            receipt,
            hold: None,
            pending: application.pending.unwrap_or(false),
        };
        Box::pin(async { Ok(witness) })
    },
    fence_owner: None,
    park: None,
    owner_fields: |application, _, fields| {
        application.called("owner fields");
        fields.insert("owner_epoch", 4_i64);
        Ok(())
    },
};

/// An admitted startup that no member has claimed yet.
fn unclaimed() -> AgentStartupClaim {
    let mut claim = live(starting().0);
    claim.receiver_epoch = None;
    claim.lease.owner_member = STARTUP_UNCLAIMED.into();
    claim.lease.lease_until_ms = 0;
    claim.lease.deadline_at_ms = 90_000;
    claim
}

/// A startup of another member with a lease until this time.
fn held(owner: &str, until_ms: i64) -> AgentStartupClaim {
    let mut claim = unclaimed();
    claim.lease.owner_member = owner.into();
    claim.lease.lease_until_ms = until_ms;
    claim
}

fn stored(claim: &AgentStartupClaim) -> Document {
    let mut row = agent_document(&claim.agent).unwrap();
    row.insert("op_lease", serialize_to_bson(&claim.lease).unwrap());
    row.insert("claim_time", DateTime::from_millis(NOW_MS));
    row
}

/// A server with this row and these parents, on which only the first writes match.
async fn server(agent: Document, parents: Rows, ended: bool, matching: usize) -> Peer {
    let left = Mutex::new(matching);
    Peer::start(move |command| {
        if command.contains_key("update") {
            let mut left = left.lock().unwrap();
            let matched = i32::from(*left > 0);
            *left = left.saturating_sub(1);
            return Some(doc! {"ok": 1, "n": matched, "nModified": matched});
        }
        let named = command.get_str("find").or(command.get_str("aggregate"));
        match named.ok()? {
            "agents" => found(command, vec![agent.clone()]),
            "members" => found(
                command,
                ended.then(|| doc! {"_id": 1}).into_iter().collect(),
            ),
            _ => parents.answer(command),
        }
    })
    .await
}

type Claimed = Result<Option<AgentStartupClaim>, GuardedWriteError>;

struct Attempt {
    retry: Option<u64>,
    observed: OnceLock<ActiveOpLease>,
}

fn attempt() -> Attempt {
    Attempt {
        retry: None,
        observed: OnceLock::new(),
    }
}

/// Claim this startup as the member `member`.
async fn claim(
    peer: &Peer,
    (application, steps): (&Application, &StartupClaimSteps<Application>),
    attempt: &Attempt,
) -> (Claimed, Vec<Document>) {
    let sandbox_id = unclaimed().sandbox.id;
    let shard_id = sandbox_shard_id(sandbox_id.as_str());
    let scope = WorkScope {
        member_instance_id: "member",
        protocol: PROTOCOL_VERSION,
        buckets: &[shard_id],
        placement_revision: 3,
    };
    let candidate = ScopedCandidate {
        id: AgentId("agt_fixture".into()),
        sandbox_id,
        shard_id,
        placement_revision: 3,
    };
    let asked = AskedStartup {
        scope: &scope,
        candidate: &candidate,
        now: DUE,
        retry_revision: attempt.retry,
        observed: &attempt.observed,
    };
    let mut session = peer.client.start_session().await.unwrap();
    let claimed = peer
        .store()
        .claim_startup((application, steps), &asked, &mut session)
        .await;
    (claimed, peer.sent())
}

/// Claim this row once with the steps of an application without parks and owners.
async fn once(row: &AgentStartupClaim) -> (Option<AgentStartupClaim>, Vec<Document>) {
    let peer = server(stored(row), rows(row), true, 9).await;
    let (claimed, sent) = claim(&peer, (&Application::new(), &STEPS), &attempt()).await;
    (claim_of(claimed), sent)
}

fn claim_of(claimed: Claimed) -> Option<AgentStartupClaim> {
    match claimed {
        Ok(claimed) => claimed,
        Err(GuardedWriteError::Invalid(text)) => panic!("{text}"),
        Err(GuardedWriteError::Mongo(error)) => panic!("{error}"),
    }
}

fn refusal<T>(claimed: Result<T, GuardedWriteError>) -> String {
    match claimed {
        Err(GuardedWriteError::Invalid(text)) => text,
        Err(GuardedWriteError::Mongo(error)) => panic!("{error}"),
        Ok(_) => panic!("accepted"),
    }
}

/// The collections that were written, in this order.
fn written(sent: &[Document]) -> Vec<&str> {
    let updates = sent.iter().filter_map(|sent| sent.get_str("update").ok());
    updates.collect()
}

/// The only update of a command.
fn update(command: &Document) -> &Document {
    command.get_array("updates").unwrap()[0]
        .as_document()
        .unwrap()
}

const WRITTEN: [&str; 5] = ["sandboxes", "workspaces", "worktrees", "agents", "agents"];

#[test]
fn a_startup_is_asked_for_by_a_named_member() {
    let sandbox_id = unclaimed().sandbox.id;
    let shard_id = sandbox_shard_id(sandbox_id.as_str());
    let candidate = ScopedCandidate {
        id: AgentId("agt_fixture".into()),
        sandbox_id,
        shard_id,
        placement_revision: 3,
    };
    let accepted = |member_instance_id, protocol, placement_revision, local| {
        let scope = WorkScope {
            member_instance_id,
            protocol,
            buckets: &[shard_id],
            placement_revision,
        };
        startup_scope_accepted(&scope, &candidate, local)
    };
    assert!(accepted("member", PROTOCOL_VERSION, 3, None));
    assert!(accepted("member", PROTOCOL_VERSION, 3, Some("member")));
    // A name of white space is a name here.
    assert!(accepted(" ", PROTOCOL_VERSION, 3, None));
    assert!(!accepted("member", PROTOCOL_VERSION, 3, Some("other")));
    assert!(!accepted("member", PROTOCOL_VERSION + 1, 3, None));
    assert!(!accepted("member", PROTOCOL_VERSION, 4, None));
    assert!(!accepted("", PROTOCOL_VERSION, 3, None));
    assert!(!accepted(STARTUP_UNCLAIMED, PROTOCOL_VERSION, 3, None));
}

#[tokio::test]
async fn a_live_startup_opens_only_with_the_end_of_its_member() {
    use MajorOpKind as K;
    let access = |kind, id, owner, until_ms| {
        let startup = StoredStartup {
            kind,
            id,
            owner,
            until_ms,
        };
        claim_access(&startup, 5, "member", "unclaimed")
    };
    for owner in ["member", "unclaimed", "", "other"] {
        assert_eq!(
            access(K::StartAgent, "start", owner, 5),
            ClaimAccess::Expired
        );
        let live = access(K::StartAgent, "start", owner, 6);
        let expected = match owner {
            "other" => ClaimAccess::EndedMember,
            _ => ClaimAccess::Refused,
        };
        assert_eq!(live, expected, "{owner}");
        assert_eq!(access(K::StartAgent, "", owner, 5), ClaimAccess::Refused);
    }
    for kind in [
        K::ClaimPreparedSandbox,
        K::ProvisionSandbox,
        K::CreateWorkspace,
        K::RemoveWorkspace,
        K::Turn,
        K::StopAgent,
        K::RestartAgent,
        K::DeleteAgent,
        K::PauseSandbox,
        K::ReviveSandbox,
        K::UpdateSandboxImage,
        K::RetireSandbox,
    ] {
        assert_eq!(access(kind, "start", "other", 5), ClaimAccess::Refused);
        assert_eq!(access(kind, "start", "other", 6), ClaimAccess::Refused);
    }

    let other = held("other", NOW_MS + 1);
    for ended in [true, false] {
        let peer = server(stored(&other), rows(&other), ended, 9).await;
        let (claimed, sent) = claim(&peer, (&Application::new(), &STEPS), &attempt()).await;
        assert_eq!(claim_of(claimed).is_some(), ended);
        let member = doc! {"ended": true, "_id": "other"};
        assert_eq!(sent[1].get_str("find").unwrap(), "members");
        assert_eq!(sent[1].get_document("filter").unwrap(), &member);
        assert_eq!(sent.len() == 2, !ended);
    }
    // The asking member and a startup without a member are not looked up.
    for owner in ["member", STARTUP_UNCLAIMED, ""] {
        let (claimed, sent) = once(&held(owner, NOW_MS + 1)).await;
        assert!(claimed.is_none());
        assert_eq!(sent.len(), 1);
    }
}

#[tokio::test]
async fn a_startup_is_claimed_from_its_due_row() {
    let row = unclaimed();
    let application = Application::new();
    let peer = server(stored(&row), rows(&row), false, 9).await;
    let first = attempt();
    let (claimed, sent) = claim(&peer, (&application, &STEPS), &first).await;
    let claimed = claim_of(claimed).unwrap();
    let mut lease = row.lease.clone();
    lease.owner_member = "member".into();
    lease.lease_until_ms = NOW_MS + ActiveOpLease::LEASE_DURATION.as_millis() as i64;
    assert_eq!(claimed.lease, lease);
    assert_eq!(claimed.agent.operation_lease(), Some(&lease));
    assert_eq!(claimed.sandbox, row.sandbox);
    assert_eq!(claimed.workspace, row.workspace);
    assert_eq!(claimed.worktree, row.worktree);
    let fences = (claimed.sandbox_fence, claimed.workspace_fence);
    assert_eq!((fences, claimed.receiver_epoch), ((Some(6), None), None));
    assert_eq!(*application.calls.lock().unwrap(), ["first command"]);
    assert_eq!(first.observed.get(), Some(&row.lease));

    let shard = i32::from(sandbox_shard_id(row.sandbox.id.as_str()));
    let ready = doc! {"$dateFromString": {
        "dateString": "$work_ready_at", "onError": null, "onNull": null,
    }};
    let due = doc! {
        "_id": "agt_fixture", "sandbox_id": row.sandbox.id.as_str(),
        "shard_id": {"$eq": shard, "$in": [shard]}, "status": "starting",
        "work_ready_at": {"$lte": DUE}, "op_lease.op_kind": "start_agent",
        "owned_workspace_cleanup_admission_v1": {"$exists": false},
        "channel_reuse_cleanup_execution": {"$exists": false},
        "$expr": {"$and": [
            {"$or": [
                {"$lte": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
                {"$and": [
                    {"$ne": ["$op_lease.owner_member", {"$literal": "member"}]},
                    {"$ne": ["$op_lease.owner_member", {"$literal": STARTUP_UNCLAIMED}]},
                ]},
            ]},
            {"$ne": [ready.clone(), null]},
            {"$lte": [ready, "$$NOW"]},
        ]},
    };
    let read = sent[0].get_array("pipeline").unwrap();
    assert_eq!(read[0], doc! {"$match": due}.into());
    assert_eq!(read[1], doc! {"$set": {"claim_time": "$$NOW"}}.into());
    assert_eq!(written(&sent), WRITTEN);
    let fields = update(sent.last().unwrap()).get_document("u").unwrap();
    let expected = doc! {"$set": {
        "startup_receiver_epoch": Bson::Null, "op_lease.owner_member": "member",
        "op_lease.lease_until_ms": lease.lease_until_ms,
        "op_lease.deadline_at_ms": lease.deadline_at_ms,
    }};
    assert_eq!(fields, &expected);

    // The first write that does not match ends the claim.
    for matching in 0..5 {
        let peer = server(stored(&row), rows(&row), false, matching).await;
        let (claimed, sent) = claim(&peer, (&application, &STEPS), &attempt()).await;
        assert!(claim_of(claimed).is_none());
        assert_eq!(written(&sent), WRITTEN[..=matching]);
    }
}

#[tokio::test]
async fn a_claim_pins_the_row_that_it_read() {
    let row = unclaimed();
    let peer = Peer::start(|_| None).await;
    let mut session = peer.client.start_session().await.unwrap();
    let lease = doc! {"op_fence": 7_i64};
    let store = peer.store();
    let due = doc! {"work_ready_at": {"$lte": DUE}};
    let pinned = store.pin_startup_claim(&row.agent, 7, &lease, due.clone(), &mut session);
    assert!(pinned.await.is_ok());
    let sent = peer.sent();
    let pin = update(&sent[0]);
    let selected = format!("{:?}", pin.get_document("q").unwrap());
    let revision = i64::try_from(row.agent.revision).unwrap();
    let observed = Bson::from(vec![due, doc! {"revision": revision, "op_lease": lease}]);
    assert!(selected.contains(&format!("{observed:?}")), "{selected}");
    let count = doc! {"$inc": {"agent_startup_claim_revision": 1_i64}};
    assert_eq!(pin.get_document("u").unwrap(), &count);
}

#[tokio::test]
async fn a_startup_keeps_who_held_it() {
    let custody = |owner, base| claim_custody(owner, "member", "unclaimed", base);
    assert_eq!(custody("unclaimed", "base"), ClaimCustody::First);
    assert_eq!(custody("unclaimed", ""), ClaimCustody::Waited);
    for base in ["base", ""] {
        assert_eq!(custody("member", base), ClaimCustody::Own);
        assert_eq!(custody("other", base), ClaimCustody::Other);
    }

    let expired = |owner| held(owner, NOW_MS).lease;
    let next = |lease, custody, now_ms| claimed_lease(lease, custody, "member", now_ms);
    let own = expired("member").reacquire_expired(NOW_MS);
    assert_eq!(next(expired("member"), ClaimCustody::Own, NOW_MS).ok(), own);
    let other = expired("other").take_over("member".into(), NOW_MS);
    assert_eq!(
        next(expired("other"), ClaimCustody::Other, NOW_MS).ok(),
        other
    );
    let early = next(expired("member"), ClaimCustody::Own, NOW_MS - 1);
    assert_eq!(refusal(early), "invalid startup custody reacquisition");
    let same = next(expired("member"), ClaimCustody::Other, NOW_MS);
    assert_eq!(refusal(same), "invalid startup custody takeover");

    // A held startup gets a new lease with the next fence.
    for owner in ["member", "other"] {
        let row = held(owner, NOW_MS);
        let (claimed, sent) = once(&row).await;
        let lease = claimed.unwrap().lease;
        assert_eq!((lease.op_fence, &*lease.owner_member), (2, "member"));
        assert_eq!(written(&sent), WRITTEN);
        let fields = update(sent.last().unwrap()).get_document("u").unwrap();
        let fields = fields.get_document("$set").unwrap();
        let stored = serialize_to_bson(&lease).unwrap();
        assert_eq!(fields.get("op_lease"), Some(&stored));
        assert_eq!(fields.get("startup_receiver_epoch"), Some(&Bson::Null));
    }
}

#[tokio::test]
async fn a_later_attempt_keeps_the_first_observation() {
    let same = |first: &u8, stored: &u8| first == stored;
    for custody in [
        ClaimCustody::First,
        ClaimCustody::Waited,
        ClaimCustody::Own,
        ClaimCustody::Other,
    ] {
        let kept = |first, now_ms| same_observation(first, &1, custody, now_ms, same);
        assert!(kept(None, 9));
        assert!(kept(Some((&1, 10)), 9));
        assert_eq!(kept(Some((&1, 9)), 9), custody == ClaimCustody::Waited);
        assert!(!kept(Some((&2, 10)), 9));
    }
    let row = unclaimed();
    let mut changed = row.lease.clone();
    changed.op_fence += 1;
    for (first, is_claimed) in [(row.lease.clone(), true), (changed, false)] {
        let peer = server(stored(&row), rows(&row), false, 9).await;
        let application = Application::new();
        let again = Attempt {
            retry: None,
            observed: OnceLock::from(first.clone()),
        };
        let (claimed, sent) = claim(&peer, (&application, &STEPS), &again).await;
        assert_eq!(claim_of(claimed).is_some(), is_claimed);
        assert_eq!(again.observed.get(), Some(&first));
        assert_eq!(written(&sent).is_empty(), !is_claimed);
        assert_eq!(application.calls.lock().unwrap().is_empty(), !is_claimed);
    }
}

#[tokio::test]
async fn a_retry_claims_only_an_untouched_startup() {
    for untouched in [true, false] {
        for base in ["", "base"] {
            assert!(retry_admitted(false, untouched, base));
            let admitted = untouched && base.is_empty();
            assert_eq!(retry_admitted(true, untouched, base), admitted);
        }
    }
    let mut waited = unclaimed();
    waited.worktree.base_commit = String::new();
    waited.agent.origin = AgentOrigin::Lifecycle {
        operation_id: "creation".into(),
    };
    waited.agent.ready_at = None;
    assert!(waited.agent.has_no_runtime_effects());
    let mut based = waited.clone();
    based.worktree.base_commit = "base".into();
    let mut opened = waited.clone();
    opened.agent.ready_at = Some(DUE.into());
    for (row, is_claimed) in [(waited, true), (based, false), (opened, false)] {
        let peer = server(stored(&row), rows(&row), false, 9).await;
        let retry = Attempt {
            retry: Some(5),
            ..attempt()
        };
        let (claimed, sent) = claim(&peer, (&Application::new(), &STEPS), &retry).await;
        let claimed = claim_of(claimed);
        assert_eq!(claimed.is_some(), is_claimed);
        let read = sent[0].get_array("pipeline").unwrap()[0].as_document();
        let due = read.unwrap().get_document("$match").unwrap();
        assert_eq!(due.get_i64("revision").unwrap(), 5);
        if let Some(claimed) = claimed {
            // The budget of a startup that waited for its Workspace begins with its claim.
            let budget = MajorOpKind::StartAgent.hard_deadline().as_millis() as i64;
            assert_eq!(claimed.lease.deadline_at_ms, NOW_MS + budget);
        }
    }
}

#[tokio::test]
async fn a_finished_first_command_ends_the_claim() {
    for (has_command, pending, waits) in [
        (false, false, true),
        (false, true, true),
        (true, true, true),
        (true, false, false),
    ] {
        assert_eq!(first_command_waits(has_command, pending), waits);
    }
    let row = unclaimed();
    for pending in [true, false] {
        let application = Application {
            pending: Some(pending),
            ..Application::new()
        };
        let peer = server(stored(&row), rows(&row), false, 9).await;
        let (claimed, sent) = claim(&peer, (&application, &STEPS), &attempt()).await;
        let claimed = claim_of(claimed);
        assert_eq!(claimed.is_some(), pending);
        assert_eq!(written(&sent).is_empty(), !pending);
        assert!(claimed
            .is_none_or(|claimed| claimed.first_command == Some(command_named("command-first"))));
    }
}

#[tokio::test]
async fn only_a_creating_worktree_is_claimed() {
    use WorktreeStatus as T;
    for status in [T::Creating, T::Ready, T::Failed, T::Removing, T::Removed] {
        assert_eq!(worktree_unstarted(status), status.name() == "creating");
    }
    let mut ready = unclaimed();
    ready.worktree.status = T::Ready;
    let (claimed, sent) = once(&ready).await;
    assert!(claimed.is_none());
    assert!(written(&sent).is_empty());
}

#[test]
fn an_unclaimed_startup_gets_its_first_lease() {
    let lease = UnclaimedLease {
        fence: 2,
        origin: 2,
        phase: OpExecPhase::Executing,
        deadline_ms: 90,
    };
    assert_eq!(assigned_terms(&lease, 10, 5, None), Ok((15, 90)));
    assert_eq!(assigned_terms(&lease, 10, 5, Some(30)), Ok((15, 40)));
    for unadmitted in [
        UnclaimedLease {
            fence: 0,
            origin: 0,
            ..lease
        },
        UnclaimedLease { origin: 1, ..lease },
        UnclaimedLease {
            phase: OpExecPhase::FencingRollback,
            ..lease
        },
    ] {
        let refused = Err(AssignRefusal::NotAdmitted);
        assert_eq!(assigned_terms(&unadmitted, i64::MAX, 5, None), refused);
    }
    let endless = assigned_terms(&lease, i64::MAX, 5, Some(30));
    assert_eq!(endless, Err(AssignRefusal::Lease));
    let endless = assigned_terms(&lease, i64::MAX - 5, 5, Some(30));
    assert_eq!(endless, Err(AssignRefusal::Deadline));

    let admitted = unclaimed().lease;
    let assign = |lease, custody, now_ms| claimed_lease(lease, custody, "member", now_ms);
    let first = assign(admitted.clone(), ClaimCustody::First, NOW_MS);
    assert_eq!(first.ok().unwrap().deadline_at_ms, admitted.deadline_at_ms);
    let mut ending = admitted.clone();
    ending.phase = OpExecPhase::FencingRollback;
    let refused = assign(ending, ClaimCustody::First, NOW_MS);
    assert_eq!(refusal(refused), "invalid unclaimed startup lease");
    let refused = assign(admitted.clone(), ClaimCustody::Waited, i64::MAX);
    assert_eq!(refusal(refused), "invalid startup custody");
    let duration = ActiveOpLease::LEASE_DURATION.as_millis() as i64;
    let refused = assign(admitted, ClaimCustody::Waited, i64::MAX - duration);
    assert_eq!(refusal(refused), "invalid startup deadline");
}

#[test]
fn recovered_startup_first_assignment_preserves_admitted_custody() {
    let start = |predecessor: Option<&ActiveOpLease>, id: &str, member: &str, now_ms| {
        let kind = MajorOpKind::StartAgent;
        ActiveOpLease::successor(predecessor, id.into(), kind, member.into(), now_ms).unwrap()
    };
    let predecessor = start(None, "original-start", "original-member", 0);
    let recovered = "recovered-start";
    let mut admitted = start(Some(&predecessor), recovered, STARTUP_UNCLAIMED, 5_000);
    admitted.lease_until_ms = 0;
    let claimed = claimed_lease(admitted.clone(), ClaimCustody::First, "next-member", 6_000);
    let claimed = claimed.ok().unwrap();
    assert_eq!(claimed.op_fence, 2);
    assert_eq!(claimed.originating_fence(), admitted.originating_fence());
    assert_eq!(claimed.op_id, admitted.op_id);
    assert_eq!(claimed.deadline_at_ms, admitted.deadline_at_ms);
    assert_eq!(claimed.owner_member, "next-member");
    assert_eq!(claimed.lease_until_ms, 11_000);
}

#[test]
fn a_takeover_stores_its_own_fence() {
    assert!(preempted(PreemptionOutcome::Applied { fence: 3 }, 3));
    assert!(!preempted(PreemptionOutcome::Applied { fence: 2 }, 3));
    assert!(!preempted(PreemptionOutcome::Applied { fence: 4 }, 3));
    assert!(!preempted(PreemptionOutcome::Superseded, 3));
    assert!(!preempted(PreemptionOutcome::StaleFence, 3));
}

fn marker() -> Document {
    doc! {"id": "park", "binding": {"runtime": "r"}, "state": "retry"}
}

#[tokio::test]
async fn every_answer_of_the_park_has_its_fields() {
    let past = |park| {
        let mut fields = doc! {"kept": 1};
        let passed = claim_past_park(park, &mut fields);
        passed.map(|passed| (passed, fields))
    };
    let kept = doc! {"kept": 1};
    assert_eq!(past(ClaimPark::Hold).ok(), Some((false, kept)));
    let without = doc! {"kept": 1, CLAIM_PROOF: Bson::Null};
    assert_eq!(past(ClaimPark::Proceed).ok(), Some((true, without)));
    let proof = doc! {"id": "park", "binding": {"runtime": "r"}};
    let bound = doc! {"kept": 1, FIELD: marker(), CLAIM_PROOF: proof.clone()};
    assert_eq!(past(ClaimPark::Retry(marker())).ok(), Some((true, bound)));
    for field in ["id", "binding"] {
        let mut damaged = marker();
        damaged.remove(field);
        assert!(refusal(past(ClaimPark::Retry(damaged))).contains(field));
    }

    let parking = StartupClaimSteps {
        park: Some(|application: &Application, _, _, _, lease, _| {
            // The park is asked with the lease that this claim will store.
            assert_eq!(lease.owner_member, "member");
            application.called("park");
            Box::pin(async move { Ok((application.park)()) })
        }),
        ..STEPS
    };
    let row = unclaimed();
    let answers: [(fn() -> ClaimPark, Option<Bson>); 3] = [
        (|| ClaimPark::Hold, None),
        (|| ClaimPark::Proceed, Some(Bson::Null)),
        (|| ClaimPark::Retry(marker()), Some(proof.into())),
    ];
    for (park, proof) in answers {
        let application = Application {
            park,
            ..Application::new()
        };
        let peer = server(stored(&row), rows(&row), false, 9).await;
        let (claimed, sent) = claim(&peer, (&application, &parking), &attempt()).await;
        assert_eq!(claim_of(claimed).is_some(), proof.is_some());
        let calls = application.calls.lock().unwrap();
        let Some(proof) = proof else {
            assert_eq!(*calls, ["first command", "park"]);
            assert_eq!(written(&sent), WRITTEN[..4]);
            continue;
        };
        assert_eq!(*calls, ["first command", "park", "owner fields"]);
        let fields = update(sent.last().unwrap()).get_document("u").unwrap();
        let fields = fields.get_document("$set").unwrap();
        assert_eq!(fields.get(CLAIM_PROOF), Some(&proof));
        assert_eq!(fields.get_i64("owner_epoch").unwrap(), 4);
        assert_eq!(fields.contains_key(FIELD), proof != Bson::Null);
    }
}

#[tokio::test]
async fn a_damaged_startup_is_not_claimed() {
    let row = unclaimed();
    let damaged = |change: fn(&mut Document)| {
        let mut row = stored(&row);
        change(&mut row);
        row
    };
    let unread = damaged(|row| drop(row.remove("record")));
    let text = <AgentRows as ReadPort>::read_agent(&unread).unwrap_err();
    let untimed = damaged(|row| drop(row.remove("claim_time")));
    let missing = untimed.get_datetime("claim_time").unwrap_err();
    for (agent, text) in [(unread, text.to_string()), (untimed, missing.to_string())] {
        let peer = server(agent, rows(&row), false, 9).await;
        let (claimed, sent) = claim(&peer, (&Application::new(), &STEPS), &attempt()).await;
        assert_eq!(refusal(claimed), text);
        assert_eq!(sent.len(), 1);
    }
    // An error of the application's step ends the claim with its text.
    let failing = StartupClaimSteps {
        park: Some(|_, _, _, _, _, _| Box::pin(async { Err(SandboxStoreError::Conflict) })),
        ..STEPS
    };
    let peer = server(stored(&row), rows(&row), false, 9).await;
    let (claimed, sent) = claim(&peer, (&Application::new(), &failing), &attempt()).await;
    assert_eq!(refusal(claimed), SandboxStoreError::Conflict.to_string());
    assert_eq!(written(&sent), WRITTEN[..4]);
}

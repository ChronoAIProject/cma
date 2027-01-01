//! The due skill of an Agent is claimed by one member, and a Workspace wait is retried by its own.
use super::{
    adoption_retirement,
    agent_startup_projection::AgentRows,
    mongo_peer::{found, Peer},
    skill_result_fence,
    startup_parents::token,
};
use cma_core_store::{
    agent_failure_pacing::{self, StoredReaders},
    agent_inspection_park,
    agent_log_segments::read_observation::ReadPort,
    agent_worker_store::work_claim::{rules::*, *},
    agent_worker_transaction::adoption_witness,
    sandbox_storage::{agent_records::agent_document, retirement_receipt::TRANSACTION_ATTEMPTS},
};
use layer2_core::{
    agent_ownership::{
        AgentPlacementTarget, Authority, ScopedCandidate, WorkScope, PROTOCOL_VERSION,
    },
    sandbox::{
        store::{AgentWorkClaimDetail as ClaimDetail, AgentWorkClaimError, SandboxStoreError},
        Agent, AgentStatus, AgentStopReason, AgentWorkLease,
    },
    sandbox_shard_id, AgentId, SandboxId,
};
use mongodb::bson::{doc, Document};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

const NOW: &str = "2026-09-05T00:31:00Z";
const UNTIL: &str = "2026-09-05T00:36:00Z";
const LATER: &str = "2026-09-05T00:31:05Z";

type Written = fn() -> Result<bool, AgentWorkClaimError>;

/// The steps of the application in the order of their calls.
#[derive(Default)]
struct Application {
    holds: bool,
    /// The stored lease belongs to an earlier owner.
    recovers: bool,
    owner_fails: bool,
    /// The answers to the writes. Without one the write is stored.
    answers: Mutex<VecDeque<Written>>,
    calls: Mutex<Vec<&'static str>>,
    written: Mutex<Vec<(u64, Agent)>>,
}

impl Application {
    fn called(&self, step: &'static str) {
        self.calls.lock().unwrap().push(step);
    }
}

fn read_agent(row: &Document) -> Result<Agent, SandboxStoreError> {
    if row.contains_key("overdue") {
        return adoption_retirement::read_agent(row);
    }
    <AgentRows as ReadPort>::read_agent(row)
}

const STEPS: WorkClaimSteps<Application> = WorkClaimSteps {
    readers: StoredReaders {
        agent: read_agent,
        versions: |_, filter| filter,
    },
    parking: true,
    adoption: true,
    hint_holds: |application, _| {
        application.called("hint");
        Box::pin(async move { application.holds })
    },
    recover_owner: |application, agent| {
        application.called("owner");
        if application.recovers {
            agent.work.lease = None;
        }
        let failed = application.owner_fails;
        Box::pin(async move {
            if failed {
                return Err(SandboxStoreError::Conflict);
            }
            Ok(())
        })
    },
    persist: |application, revision, agent| {
        application.called("write");
        let mut written = application.written.lock().unwrap();
        written.push((revision, *agent));
        let answer = application.answers.lock().unwrap().pop_front();
        Box::pin(async move { answer.map_or(Ok(true), |answer| answer()) })
    },
};

/// An Agent whose pending skill is due and that no worker holds.
fn due() -> Agent {
    let mut agent = skill_result_fence::agent();
    agent.work.lease = None;
    agent.work.ready_at = "2026-09-05T00:30:00Z".into();
    agent
}

fn stored(agent: &Agent) -> Document {
    agent_document(agent).unwrap()
}

type Claimed = Result<Option<Agent>, AgentWorkClaimError>;

/// Claim from a server that answers each read of the Agent with the next row.
async fn claim(
    application: &Application,
    steps: &WorkClaimSteps<Application>,
    rows: Vec<Document>,
) -> (Claimed, Vec<Document>) {
    served(application, steps, rows, |command| {
        found(command, Vec::new())
    })
    .await
}

/// The same with these answers to the reads of other rows.
async fn served(
    application: &Application,
    steps: &WorkClaimSteps<Application>,
    rows: Vec<Document>,
    others: fn(&Document) -> Option<Document>,
) -> (Claimed, Vec<Document>) {
    let rows = Mutex::new(VecDeque::from(rows));
    let peer = Peer::start(move |command| {
        if command.contains_key("aggregate") {
            return others(command);
        }
        if command.get_str("find").ok()? != "agents" {
            return others(command);
        }
        let mut rows = rows.lock().unwrap();
        let row = if rows.len() > 1 {
            rows.pop_front()
        } else {
            rows.front().cloned()
        };
        if let Some(refused) = row.as_ref().filter(|row| row.contains_key("errmsg")) {
            return Some(refused.clone());
        }
        found(command, row.into_iter().collect())
    })
    .await;
    let id = AgentId("agt_fixture".into());
    let asked = AskedWork {
        id: &id,
        holder: "member",
        now: NOW,
        expires_at: UNTIL,
    };
    let claimed = peer.store().claim_work((application, steps), &asked).await;
    (claimed, peer.sent())
}

fn claim_of(claimed: Claimed) -> Option<Agent> {
    match claimed {
        Ok(claimed) => claimed,
        Err(error) => panic!("{}", error.store_error),
    }
}

fn failure(claimed: Claimed) -> (SandboxStoreError, Option<ClaimDetail>) {
    match claimed {
        Err(error) => (error.store_error, error.detail),
        Ok(_) => panic!("the claim has an answer"),
    }
}

/// The names of the collections that were read, in this order.
fn read(sent: &[Document]) -> Vec<&str> {
    let reads = sent.iter().filter_map(|sent| {
        let read = sent.get_str("find").or(sent.get_str("aggregate"));
        read.ok()
    });
    reads.collect()
}

#[tokio::test]
async fn only_a_ready_agent_is_claimed() {
    use AgentStatus as S;
    for status in [
        S::Starting,
        S::Ready,
        S::Working,
        S::WaitingApproval,
        S::Paused,
        S::Stopping,
        S::Stopped,
        S::Restarting,
        S::Deleting,
        S::Failed,
        S::Deleted,
    ] {
        for stop_requested in [true, false] {
            for due in [true, false] {
                let claims = status == S::Ready && !stop_requested && due;
                assert_eq!(claimable(status, stop_requested, due), claims);
            }
        }
    }

    let agent = due();
    let application = Application::default();
    let (claimed, sent) = claim(&application, &STEPS, vec![stored(&agent)]).await;
    let mut expected = agent.clone();
    expected.revision = 6;
    expected.work.next_fence = agent.work.next_fence + 1;
    expected.work.lease = Some(AgentWorkLease {
        holder: "member".into(),
        fence: agent.work.next_fence,
        expires_at: UNTIL.into(),
    });
    let claimed = claim_of(claimed).unwrap();
    assert_eq!(claimed, expected);
    let id = sent[0].get_document("filter").unwrap();
    assert_eq!(id, &doc! {"_id": "agt_fixture"});
    assert_eq!(read(&sent), ["agents"]);
    let calls = application.calls.into_inner().unwrap();
    assert_eq!(calls, ["hint", "owner", "write"]);
    let written = application.written.into_inner().unwrap();
    assert_eq!(written, [(5, expected)]);

    let unclaimed = [
        Agent {
            status: S::Working,
            ..due()
        },
        Agent {
            requested_stop_reason: Some(AgentStopReason::Owner),
            ..due()
        },
        {
            let mut early = due();
            early.work.ready_at = LATER.into();
            early
        },
    ];
    for agent in unclaimed {
        let application = Application::default();
        let (claimed, _) = claim(&application, &STEPS, vec![stored(&agent)]).await;
        assert!(claim_of(claimed).is_none());
        assert!(application.written.into_inner().unwrap().is_empty());
    }
    // An Agent without a row has no work.
    let (claimed, sent) = claim(&Application::default(), &STEPS, vec![]).await;
    assert!(claim_of(claimed).is_none());
    assert_eq!(sent.len(), 1);
}

#[tokio::test]
async fn a_startup_is_not_claimed_as_work() {
    assert!(starts(Some("start_agent")));
    for other in [None, Some(""), Some("start_agents"), Some("restart_agent")] {
        assert!(!starts(other));
    }
    for (lease, is_claimed) in [
        (doc! {"op_kind": "start_agent"}, false),
        (doc! {"op_kind": 7}, true),
        (doc! {}, true),
    ] {
        let mut row = stored(&due());
        row.insert("op_lease", lease);
        // Only the test for a startup may read this damaged operation.
        let steps = WorkClaimSteps {
            readers: StoredReaders {
                agent: |_| Ok(due()),
                ..STEPS.readers
            },
            ..STEPS
        };
        let application = Application::default();
        let (claimed, _) = claim(&application, &steps, vec![row]).await;
        assert_eq!(claim_of(claimed).is_some(), is_claimed);
        assert_eq!(application.calls.lock().unwrap().is_empty(), !is_claimed);
    }
}

#[tokio::test]
async fn a_parked_agent_is_not_claimed() {
    let mut marked = stored(&due());
    marked.insert(agent_inspection_park::FIELD, doc! {"state": "parked"});
    let parked: fn(&Document) -> _ = |command| found(command, vec![doc! {"_id": "agt_fixture"}]);
    let free: fn(&Document) -> _ = |command| found(command, Vec::new());
    for (parking, answer, is_claimed) in [
        (true, parked, false),
        (true, free, true),
        (false, parked, true),
    ] {
        let steps = WorkClaimSteps { parking, ..STEPS };
        let application = Application::default();
        let (claimed, sent) = served(&application, &steps, vec![marked.clone()], answer).await;
        assert_eq!(claim_of(claimed).is_some(), is_claimed);
        assert_eq!(read(&sent).len(), 1 + usize::from(parking));
    }
    // A row without a park is not asked for one.
    let (claimed, sent) = served(
        &Application::default(),
        &STEPS,
        vec![stored(&due())],
        parked,
    )
    .await;
    assert!(claim_of(claimed).is_some());
    assert_eq!(read(&sent), ["agents"]);
}

#[test]
fn only_an_active_park_holds_its_work() {
    for (named, active) in [(true, true), (true, false), (false, true), (false, false)] {
        assert_eq!(park_holds(named, active), named && active);
    }
}

#[tokio::test]
async fn a_retired_adoption_is_read_again() {
    for (retired, adoption) in [(true, true), (true, false), (false, true), (false, false)] {
        assert_eq!(read_again(retired, adoption), retired && adoption);
    }
    let mut overdue = adoption_retirement::stored();
    overdue.insert("overdue", true);
    for adoption in [true, false] {
        let steps = WorkClaimSteps { adoption, ..STEPS };
        let application = Application::default();
        let rows = vec![overdue.clone(), overdue.clone(), stored(&due())];
        let (claimed, sent) = claim(&application, &steps, rows).await;
        // The retirement was written. Only with adoption the claim continues.
        assert!(sent
            .iter()
            .any(|sent| sent.get_str("update").ok() == Some("agents")));
        assert_eq!(claim_of(claimed).is_some(), adoption);
        let agents = read(&sent).iter().filter(|name| **name == "agents").count();
        assert_eq!(agents, 2 + usize::from(adoption));
        assert_eq!(application.calls.lock().unwrap().is_empty(), !adoption);
    }
}

#[tokio::test]
async fn a_live_lease_holds_its_work() {
    let later = |until: &u8, now: &u8| until > now;
    assert!(work_held(Some(&6), &5, later));
    assert!(!work_held(Some(&5), &5, later));
    assert!(!work_held(Some(&4), &5, later));
    assert!(!work_held(None, &5, later));

    let held = |expires_at: &str| {
        let mut agent = due();
        agent.work.lease = Some(AgentWorkLease {
            holder: "other".into(),
            fence: 1,
            expires_at: expires_at.into(),
        });
        agent.work.next_fence = 2;
        agent
    };
    for (expires_at, recovers, is_claimed) in [
        (LATER, false, false),
        (NOW, false, true),
        // The lease of an earlier owner is dropped before it is compared.
        (LATER, true, true),
    ] {
        let application = Application {
            recovers,
            ..Application::default()
        };
        let row = stored(&held(expires_at));
        let (claimed, _) = claim(&application, &STEPS, vec![row]).await;
        assert_eq!(claim_of(claimed).is_some(), is_claimed);
        let calls = application.calls.into_inner().unwrap();
        assert_eq!(calls.len(), 2 + usize::from(is_claimed));
    }
}

#[tokio::test]
async fn a_hint_of_the_application_holds_a_claim() {
    let application = Application {
        holds: true,
        ..Application::default()
    };
    let (claimed, _) = claim(&application, &STEPS, vec![stored(&due())]).await;
    assert!(claim_of(claimed).is_none());
    assert_eq!(*application.calls.lock().unwrap(), ["hint"]);
}

#[tokio::test]
async fn a_stored_hint_delays_a_claim_until_a_parent_changes() {
    // This Agent may reattach, and its own ready time has not come.
    let mut agent = due();
    agent.conversation.conversation_id = Some("conversation".into());
    agent.work.ready_at = LATER.into();
    agent.work.attempts = 2;
    let hint = doc! {
        "class": "agent_runtime_unavailable", "agent_revision": 5_i64,
        "command_admission_generation": 0_i64, "attempts": 2, "repeats": 1,
        "sandbox_revision": 3_i64, "workspace_revision": 3_i64, "worktree_revision": 3_i64,
        "ready_at": LATER, "until": UNTIL,
    };
    let mut row = stored(&agent);
    row.insert(agent_failure_pacing::FIELD, hint);
    let kept: fn(&Document) -> _ = |command| {
        found(
            command,
            vec![doc! {"revision": 3_i64, "record": {"revision": 3_i64}}],
        )
    };
    let moved: fn(&Document) -> _ = |command| {
        found(
            command,
            vec![doc! {"revision": 4_i64, "record": {"revision": 4_i64}}],
        )
    };
    let application = Application::default();
    let (claimed, sent) = served(&application, &STEPS, vec![row.clone()], kept).await;
    assert!(claim_of(claimed).is_none());
    assert_eq!(
        read(&sent),
        ["agents", "sandboxes", "workspaces", "worktrees"]
    );
    let (claimed, sent) = served(&application, &STEPS, vec![row], moved).await;
    assert_eq!(claim_of(claimed).unwrap().work.ready_at, NOW);
    assert_eq!(read(&sent), ["agents", "sandboxes"]);
}

#[test]
fn a_claim_writes_the_next_revision() {
    assert_eq!(next_revision(0), Some(1));
    assert_eq!(next_revision(u64::MAX - 1), Some(u64::MAX));
    assert_eq!(next_revision(u64::MAX), None);
}

#[tokio::test]
async fn only_a_conflict_is_tried_again() {
    let conflicts = |error: &u8| *error == 3;
    assert_eq!(claim_end(Ok(true), conflicts), ClaimEnd::Claimed);
    assert_eq!(claim_end(Ok(false), conflicts), ClaimEnd::Refused);
    assert_eq!(claim_end(Err(3), conflicts), ClaimEnd::Again);
    assert_eq!(claim_end(Err(4), conflicts), ClaimEnd::Failed(4));

    let lost: Written = || Err(SandboxStoreError::Conflict.into());
    let refused: Written = || Ok(false);
    let failed: Written = || {
        let error = SandboxStoreError::Unavailable("written".into());
        Err(AgentWorkClaimError::with_detail(error, ClaimDetail::Driver))
    };
    let after = |answers: Vec<Written>| Application {
        answers: Mutex::new(answers.into()),
        ..Application::default()
    };
    let rows = || vec![stored(&due())];

    let application = after(vec![lost]);
    let (claimed, sent) = claim(&application, &STEPS, rows()).await;
    assert!(claim_of(claimed).is_some());
    assert_eq!(read(&sent).len(), 2);
    let (claimed, sent) = claim(&after(vec![refused]), &STEPS, rows()).await;
    assert!(claim_of(claimed).is_none());
    assert_eq!(read(&sent).len(), 1);
    let (claimed, sent) = claim(&after(vec![failed]), &STEPS, rows()).await;
    let error = SandboxStoreError::Unavailable("written".into());
    assert_eq!(failure(claimed), (error, Some(ClaimDetail::Driver)));
    assert_eq!(read(&sent).len(), 1);
    // A claim that always loses ends with the conflict.
    let application = after(vec![lost; TRANSACTION_ATTEMPTS]);
    let (claimed, sent) = claim(&application, &STEPS, rows()).await;
    assert_eq!(failure(claimed), (SandboxStoreError::Conflict, None));
    assert_eq!(read(&sent).len(), TRANSACTION_ATTEMPTS);
}

#[tokio::test]
async fn a_failed_step_ends_the_claim_with_its_name() {
    let refused = doc! {"ok": 0, "code": 13_i32, "codeName": "Fixture", "errmsg": "no read"};
    let (claimed, _) = claim(&Application::default(), &STEPS, vec![refused]).await;
    let (error, detail) = failure(claimed);
    assert!(matches!(error, SandboxStoreError::Unavailable(text) if text.contains("no read")));
    assert_eq!(detail, Some(ClaimDetail::Read));

    let mut unread = stored(&due());
    unread.remove("record");
    let text = read_agent(&unread).unwrap_err();
    let (claimed, _) = claim(&Application::default(), &STEPS, vec![unread]).await;
    assert_eq!(failure(claimed), (text, None));

    let mut damaged = adoption_retirement::stored();
    damaged.insert("overdue", true);
    damaged.insert(adoption_witness::FIELD, "damaged");
    let (claimed, _) = claim(&Application::default(), &STEPS, vec![damaged]).await;
    let custody = Some(ClaimDetail::PublicationCustody);
    assert_eq!(failure(claimed), (adoption_witness::unavailable(), custody));

    let application = Application {
        owner_fails: true,
        ..Application::default()
    };
    let (claimed, _) = claim(&application, &STEPS, vec![stored(&due())]).await;
    let owner = (SandboxStoreError::Conflict, Some(ClaimDetail::Read));
    assert_eq!(failure(claimed), owner);
}

fn target(agent: &str) -> AgentPlacementTarget {
    AgentPlacementTarget {
        agent_id: AgentId(agent.into()),
        sandbox_id: SandboxId("sbx_lifecycle".into()),
    }
}

fn retry<'a>(id: &'a AgentId, holder: &'a str, now: &'a str) -> AskedWork<'a> {
    AskedWork {
        id,
        holder,
        now,
        expires_at: UNTIL,
    }
}

fn authority(remaining: Duration) -> Arc<Authority> {
    Authority::new(token(), tokio::time::Instant::now() + remaining)
}

#[tokio::test]
async fn a_retry_needs_the_authority_of_its_member() {
    assert!(retry_held(true, "member", "member"));
    assert!(!retry_held(false, "member", "member"));
    assert!(!retry_held(true, "other", "member"));
    assert!(!retry_held(true, "", "member"));

    let id = AgentId("agt_fixture".into());
    let member = token().instance_id;
    let unread = || -> Option<&AgentPlacementTarget> { panic!("the placement is not asked for") };
    let live = authority(Duration::from_secs(60));
    assert!(retried_sandbox(&live, unread, &retry(&id, "nobody", NOW)).is_none());
    let ended = authority(Duration::ZERO);
    assert!(retried_sandbox(&ended, unread, &retry(&id, &member, NOW)).is_none());
}

#[tokio::test]
async fn a_retry_stays_on_its_own_agent() {
    assert!(retry_placed(Some("agent"), "agent"));
    assert!(!retry_placed(Some("other"), "agent"));
    assert!(!retry_placed(None, "agent"));

    let id = AgentId("agt_fixture".into());
    let member = token().instance_id;
    let live = authority(Duration::from_secs(60));
    let asked = retry(&id, &member, NOW);
    let (own, other) = (target("agt_fixture"), target("agt_other"));
    let sandbox = retried_sandbox(&live, || Some(&own), &asked);
    assert_eq!(sandbox, Some(&own.sandbox_id));
    assert!(retried_sandbox(&live, || Some(&other), &asked).is_none());
    assert!(retried_sandbox(&live, || None, &asked).is_none());
}

#[test]
fn a_retry_runs_in_the_placement_of_its_member() {
    assert_eq!(retry_placement("member", 4, "member"), Some(4));
    assert_eq!(retry_placement("other", 4, "member"), None);

    let id = AgentId("agt_fixture".into());
    let sandbox_id = target("agt_fixture").sandbox_id;
    let startup = |member_instance_id, now| {
        let scope = WorkScope {
            member_instance_id,
            protocol: PROTOCOL_VERSION,
            buckets: &[1, 2],
            placement_revision: 4,
        };
        retried_startup(&scope, &sandbox_id, &retry(&id, "member", now))
    };
    let candidate = ScopedCandidate {
        id: id.clone(),
        shard_id: sandbox_shard_id("sbx_lifecycle"),
        sandbox_id: sandbox_id.clone(),
        placement_revision: 4,
    };
    let seconds = SystemTime::UNIX_EPOCH + Duration::from_secs(1);
    let expected = Some((candidate, seconds));
    assert_eq!(startup("member", "1970-01-01T00:00:01Z"), expected);
    assert_eq!(startup("other", "1970-01-01T00:00:01Z"), None);
    assert_eq!(startup("member", "tomorrow"), None);
}

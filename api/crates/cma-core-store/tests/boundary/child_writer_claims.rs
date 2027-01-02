use super::agent_log_legacy_proof::checkpoint;
use super::played_server::{self, aborted, page, refused, sent, take, uncertain, Server};
use super::retained_decisions;
use cma_core_store::agent_log_segments::TransactionLogError;
use cma_core_store::agent_log_storage::{
    legacy_append::integrity_document, parse_integrity, summary::LogSummary, INTEGRITY_FIELD,
};
use cma_core_store::child_writer_claims::{rules::*, *};
use cma_core_store::transaction_terminal::guarded::GuardedSession;
use cma_core_store::work_publication::FenceError;
use cma_core_store::CoreStore;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{AgentWorkClaimDetail as Detail, SandboxStoreError};
use layer2_core::sandbox::{
    Agent, AgentOrigin, AgentStatus, RuntimeBinding, Sandbox, SandboxStatus,
};
use layer2_core::SubjectId;
use mongodb::bson::{doc, serialize_to_bson, Bson, Document, Timestamp};
use mongodb::error::Error;
use mongodb::Client;

const PARKED: &str = "parked_inspection";
const MARKER: &str = "pending_adoption";
const AT: Timestamp = Timestamp {
    time: 1_794_000_000,
    increment: 1,
};

/// The Agent as it is stored. Its claim writes the next revision.
fn observed() -> Agent {
    let mut agent = retained_decisions::agent();
    agent.conversation.last_seq = 9;
    agent.title = Some("title".into());
    agent
}

fn claimed() -> Agent {
    let mut agent = observed();
    agent.revision += 1;
    agent
}

fn sandbox() -> Sandbox {
    let mut sandbox = retained_decisions::sandbox();
    sandbox.status = SandboxStatus::Active;
    sandbox.retired_at = None;
    sandbox
}

fn row<T: serde::Serialize>(id: &str, record: &T) -> Document {
    doc! {"_id": id, "record": serialize_to_bson(record).unwrap()}
}

fn agent_row(agent: &Agent) -> Document {
    row(agent.id.as_str(), agent)
}

fn sandbox_row(sandbox: &Sandbox) -> Document {
    row(sandbox.id.as_str(), sandbox)
}

fn record<T: serde::de::DeserializeOwned>(row: &Document) -> Result<T, SandboxStoreError> {
    let record = row.get("record").cloned().unwrap_or_default();
    mongodb::bson::deserialize_from_bson(record)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

/// The failure that one step of the application reports.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fault {
    OpenTimeout,
    OpenDriver,
    EffectRead,
    EffectRefused,
    AdoptionRefused,
    LogDriver,
    HintRefused,
}

/// What the application answers beside the played server.
#[derive(Clone, Default)]
struct Application {
    client: Option<Client>,
    fault: Option<Fault>,
    adoption_waits: bool,
    retry_held: bool,
    parks: bool,
    waits_for_parent: bool,
}

struct Fixture {
    client: Client,
    store: CoreStore,
    server: Server,
    application: Application,
}

impl Fixture {
    async fn new() -> Self {
        let (client, server) = played_server::start().await;
        Self {
            store: CoreStore::new(client.database(played_server::DATABASE)),
            application: Application {
                client: Some(client.clone()),
                ..Application::default()
            },
            client,
            server,
        }
    }

    /// Prepare the two records of one attempt.
    fn attempt(&self, sandbox: Document, agent: Document) {
        let mut server = self.server.lock().unwrap();
        server.find("sandboxes", page(vec![sandbox]));
        server.find("agents", page(vec![agent]));
    }

    async fn claim(&self, agent: Agent) -> Result<bool, (SandboxStoreError, Option<Detail>)> {
        let claim = self.application.claim(&agent);
        persist_observed(&self.client, &self.store, 5, Box::new(agent), claim)
            .await
            .map_err(|error| (error.store_error, error.detail))
    }
}

fn failure() -> Error {
    Error::custom("driver")
}

fn envelope(current: &Agent, _: &Document) -> Result<Document, SandboxStoreError> {
    Ok(doc! {"_id": current.id.as_str(), "revision": 5_i64})
}

/// The proof of the old log format at the present head of this Agent.
fn stored_proof(agent: &Agent) -> Document {
    let head = agent.conversation.last_seq;
    let summary = LogSummary {
        entry_count: head,
        encoded_bytes: 90,
        head_hash: [7; 32],
        ..Default::default()
    };
    let semantic = checkpoint(agent, head, true);
    integrity_document(agent, &summary, agent.revision, semantic).unwrap()
}

impl Application {
    fn claim(&self, agent: &Agent) -> WriterClaim<'_, Self> {
        WriterClaim {
            store: self,
            owner: self.owner(agent),
            holds: self.holds(),
            log: ClaimLog {
                head: |application, _, _, _| {
                    Box::pin(async move {
                        match application.fault {
                            Some(Fault::LogDriver) => Err(TransactionLogError::Driver(failure())),
                            _ => Ok(None),
                        }
                    })
                },
                carry: |_, _, _, _, _| unreachable!("the fixture has an ordinary log"),
            },
            readers: ClaimReaders {
                agent: record,
                sandbox: record,
                create_owns_workspace: |_, _| unreachable!("no work is published here"),
                envelope_filter: envelope,
            },
            settle: |proof| Box::pin(async move { Ok(proof.await) }),
        }
    }

    fn owner(&self, agent: &Agent) -> ClaimOwner<Self> {
        ClaimOwner {
            member: Some(format!("member of {}", agent.id.as_str())),
            open: |application, member| {
                assert_eq!(member, Some("member of agt_fixture"));
                Box::pin(async move {
                    match application.fault {
                        Some(Fault::OpenTimeout) => return Err(OpenFailure::Timeout),
                        Some(Fault::OpenDriver) => return Err(OpenFailure::Driver(failure())),
                        _ => {}
                    }
                    let session = application.client.as_ref().unwrap().start_session().await;
                    let session = session.map_err(OpenFailure::Driver)?;
                    Ok((GuardedSession::from(session), None))
                })
            },
            fence: |application, agent, _| {
                assert_eq!(agent.as_str(), "agt_fixture");
                Box::pin(async move {
                    match application.fault {
                        Some(Fault::EffectRead) => Err(ClaimError::read(failure())),
                        Some(Fault::EffectRefused) => {
                            Err(ClaimError::domain(SandboxStoreError::Conflict))
                        }
                        _ => Ok(()),
                    }
                })
            },
            fields: |_, _, fields| {
                fields.insert("owner_epoch", 3_i64);
                Ok(())
            },
        }
    }

    fn holds(&self) -> ClaimHolds<Self> {
        ClaimHolds {
            adoption: |application, _, _, _, _| {
                Box::pin(async move {
                    match application.fault {
                        Some(Fault::AdoptionRefused) => Err(SandboxStoreError::Conflict.into()),
                        _ => Ok(!application.adoption_waits),
                    }
                })
            },
            adoption_marker: |_| (MARKER, true),
            retry: |application, _, _, _| {
                Box::pin(async move {
                    match application.fault {
                        Some(Fault::HintRefused) => Err(SandboxStoreError::NotFound),
                        _ => Ok(application.retry_held),
                    }
                })
            },
            inspection_field: self.parks.then_some(PARKED),
            waits_for_parent: self.waits_for_parent,
        }
    }
}

const PARENT: [&str; 3] = ["aggregate", "find sandboxes", "update sandboxes"];
const CHILD: &str = "find agents";
const ABORT: &str = "abortTransaction";

fn conflict() -> Result<bool, (SandboxStoreError, Option<Detail>)> {
    Err((SandboxStoreError::Conflict, None))
}

fn unavailable(
    result: Result<bool, (SandboxStoreError, Option<Detail>)>,
    text: &str,
    detail: Detail,
) {
    let Err((SandboxStoreError::Unavailable(found), given)) = result else {
        panic!("unavailable, not {result:?}");
    };
    assert!(found.contains(text), "{found}");
    assert_eq!(given, Some(detail));
}

#[tokio::test]
async fn a_claim_writes_the_agent_that_it_observed() {
    assert!(claim_is_next(5, 6));
    for (observed, claimed) in [(5, 5), (5, 7), (5, 4), (u64::MAX, 0)] {
        assert!(!claim_is_next(observed, claimed));
    }

    let fixture = Fixture::new().await;
    assert_eq!(fixture.claim(observed()).await, conflict());
    assert!(sent(&fixture.server).is_empty());

    let mut proved = agent_row(&observed());
    proved.insert(INTEGRITY_FIELD, stored_proof(&observed()));
    fixture.attempt(sandbox_row(&sandbox()), proved);
    assert_eq!(fixture.claim(claimed()).await, Ok(true));
    let commands = take(&fixture.server);
    let names: Vec<_> = commands
        .iter()
        .map(|command| command.keys().next().unwrap().as_str())
        .collect();
    let order = [
        "aggregate",
        "find",
        "update",
        "find",
        "update",
        "commitTransaction",
    ];
    assert_eq!(names, order);
    let written = |place: usize| {
        let update = commands[place].get_array("updates").unwrap()[0].as_document();
        let part = |name: &str| update.unwrap().get_document(name).unwrap().clone();
        (part("q"), part("u"))
    };
    let (parent, fence) = written(2);
    assert_eq!(parent.get_str("_id").unwrap(), "sbx_lifecycle");
    assert_eq!(parent.get_i64("revision").unwrap(), 7);
    assert_eq!(fence, doc! {"$inc": {"runtime_writer_claim_fence": 1_i64}});
    let (child, change) = written(4);
    let envelope = envelope(&observed(), &doc! {}).unwrap();
    let filter = child_claim_filter(envelope, &claimed(), &doc! {}, (MARKER, true)).unwrap();
    assert_eq!(child, filter);
    let fields = change.get_document("$set").unwrap();
    assert_eq!(fields.get_i64("revision").unwrap(), 6);
    assert_eq!(fields.get_i64("owner_epoch").unwrap(), 3);
    let carried = parse_integrity(fields).unwrap().unwrap();
    assert_eq!(carried.bound_agent_revision, 6);
}

#[tokio::test]
async fn a_held_parent_or_child_takes_no_writer() {
    let open = ClaimParent {
        owner: "alice",
        agent_owner: "alice",
        archive_pending: false,
        captured: false,
        status: SandboxStatus::Active,
    };
    // Only a rotating parent holds. The rule reads no other status.
    for status in [
        SandboxStatus::Provisioning,
        SandboxStatus::Active,
        SandboxStatus::Pausing,
        SandboxStatus::Paused,
        SandboxStatus::Reviving,
        SandboxStatus::Rotating,
        SandboxStatus::Retiring,
        SandboxStatus::Failed,
        SandboxStatus::Retired,
    ] {
        let parent = ClaimParent { status, ..open };
        let answer = if status == SandboxStatus::Rotating {
            ParentAnswer::Hold
        } else {
            ParentAnswer::Admit
        };
        assert_eq!(parent_answer(parent), answer, "{status:?}");
    }
    for (parent, answer) in [
        (
            ClaimParent {
                archive_pending: true,
                ..open
            },
            ParentAnswer::Hold,
        ),
        (
            ClaimParent {
                captured: true,
                ..open
            },
            ParentAnswer::Hold,
        ),
        (
            ClaimParent {
                owner: "alicia",
                ..open
            },
            ParentAnswer::NotFound,
        ),
        (
            ClaimParent {
                owner: "alicia",
                captured: true,
                ..open
            },
            ParentAnswer::NotFound,
        ),
    ] {
        assert_eq!(parent_answer(parent), answer, "{parent:?}");
    }

    // A restored connection counts only once its operation has published Active. Until then the parent holds.
    let mut agent = observed();
    agent.conversation.conversation_id = Some("conversation-1".into());
    let mut parent = sandbox();
    parent.runtime = Some(RuntimeBinding {
        boot_id: None,
        runtime_id: "runtime-1".into(),
        runtime_version: "1".into(),
        provision_generation: agent.conversation.runtime_generation,
        bound_at: parent.updated_at.clone(),
    });
    let revive = MajorOpKind::ReviveSandbox;
    let lease = ActiveOpLease::successor(None, "revive".into(), revive, "member".into(), 1);
    parent.hydrate_operation_lease(lease);
    assert!(parent.restored_connection_is_ready(&agent));
    parent.status = SandboxStatus::Rotating;
    assert!(!parent.restored_connection_is_ready(&agent));
    let fixture = Fixture::new().await;
    fixture.attempt(sandbox_row(&parent), agent_row(&agent));
    agent.revision += 1;
    assert_eq!(fixture.claim(agent).await, Ok(false));
    assert_eq!(
        sent(&fixture.server),
        ["aggregate", "find sandboxes", ABORT]
    );

    for (adoption_waits, retry_held) in [(true, false), (false, true)] {
        let mut fixture = Fixture::new().await;
        fixture.application.adoption_waits = adoption_waits;
        fixture.application.retry_held = retry_held;
        fixture.attempt(sandbox_row(&sandbox()), agent_row(&observed()));
        assert_eq!(fixture.claim(claimed()).await, Ok(false));
        assert_eq!(
            sent(&fixture.server),
            [&PARENT[..], &[CHILD, ABORT]].concat()
        );
    }
}

#[tokio::test]
async fn a_changed_record_is_a_conflict() {
    let head = ClaimedHead {
        revision: 5,
        observed_revision: 5,
        sequence: 9,
        claimed_sequence: 9,
    };
    assert!(child_is_current(head));
    assert!(!child_is_current(ClaimedHead {
        revision: 6,
        ..head
    }));
    assert!(!child_is_current(ClaimedHead {
        sequence: 10,
        ..head
    }));

    let absent = Err((SandboxStoreError::NotFound, None));
    let fixture = Fixture::new().await;
    assert_eq!(fixture.claim(claimed()).await, absent);
    let mut foreign = sandbox();
    foreign.owner = SubjectId("another".into());
    fixture.attempt(sandbox_row(&foreign), agent_row(&observed()));
    assert_eq!(fixture.claim(claimed()).await, absent);
    let fixture = Fixture::new().await;
    fixture
        .server
        .lock()
        .unwrap()
        .find("sandboxes", page(vec![sandbox_row(&sandbox())]));
    assert_eq!(fixture.claim(claimed()).await, absent);

    let mut written = observed();
    written.conversation.last_seq += 1;
    for changed in [claimed(), written] {
        let fixture = Fixture::new().await;
        fixture.attempt(sandbox_row(&sandbox()), agent_row(&changed));
        assert_eq!(fixture.claim(claimed()).await, conflict());
        assert_eq!(
            sent(&fixture.server),
            [&PARENT[..], &[CHILD, ABORT]].concat()
        );
    }
    for unmatched in ["sandboxes", "agents"] {
        let fixture = Fixture::new().await;
        fixture.server.lock().unwrap().unmatched = Some(unmatched);
        fixture.attempt(sandbox_row(&sandbox()), agent_row(&observed()));
        assert_eq!(fixture.claim(claimed()).await, conflict());
        let sent = sent(&fixture.server);
        assert_eq!(
            sent[sent.len() - 2..],
            [format!("update {unmatched}"), ABORT.into()]
        );
    }
}

#[tokio::test]
async fn a_parked_inspection_holds_its_own_operation() {
    let parked = |operation: &str, fence: i64, confirmed: Option<bool>| {
        let mut marker = doc! {"operation": operation, "fence": fence};
        if let Some(confirmed) = confirmed {
            marker.insert("inspection_confirmed", confirmed);
        }
        let mut row = agent_row(&observed());
        row.insert("op_lease", doc! {"op_id": "start-1", "op_fence": 4_i64});
        row.insert(PARKED, marker);
        row
    };
    let mut unnumbered = parked("start-1", 4, None);
    unnumbered.insert("op_lease", doc! {"op_id": "start-1"});
    let mut unparked = parked("start-1", 4, None);
    unparked.remove(PARKED);
    for (row, held) in [
        (parked("start-1", 4, None), true),
        (parked("start-1", 4, Some(false)), true),
        (parked("start-1", 4, Some(true)), false),
        (parked("start-2", 4, None), false),
        (parked("start-1", 3, None), false),
        (unnumbered, false),
        (unparked, false),
    ] {
        assert_eq!(
            has_numbered_inspection_hold(&row, PARKED),
            Ok(held),
            "{row}"
        );
        for parks in [true, false] {
            let mut fixture = Fixture::new().await;
            fixture.application.parks = parks;
            fixture.attempt(sandbox_row(&sandbox()), row.clone());
            assert_eq!(fixture.claim(claimed()).await, Ok(!(parks && held)));
        }
    }
    let unnamed = InspectionMarker {
        operation: None,
        parked_operation: None,
        fence: Some(4),
        parked_fence: Some(4),
        confirmed: None,
    };
    assert!(!inspection_is_held(unnamed));
}

#[tokio::test]
async fn an_inspection_that_cannot_be_read_ends_the_claim() {
    let corrupt = || SandboxStoreError::Corrupt("invalid parked Agent inspection".into());
    let stored = || {
        let mut row = agent_row(&observed());
        row.insert("op_lease", doc! {"op_id": "start-1", "op_fence": 4_i64});
        row.insert(PARKED, doc! {"operation": "start-1", "fence": 4_i64});
        row
    };
    let mut unreadable = Vec::new();
    for (part, field) in [
        ("op_lease", "op_id"),
        ("op_lease", "op_fence"),
        (PARKED, "operation"),
        (PARKED, "fence"),
        (PARKED, "inspection_confirmed"),
    ] {
        let mut row = stored();
        let fields = row.get_document_mut(part).unwrap();
        fields.insert(field, doc! {});
        unreadable.push(row);
    }
    for part in ["op_lease", PARKED] {
        let mut row = stored();
        row.insert(part, "text");
        unreadable.push(row);
    }
    for row in unreadable {
        let hold = has_numbered_inspection_hold(&row, PARKED);
        assert_eq!(hold, Err(corrupt()), "{row}");
        for parks in [true, false] {
            let mut fixture = Fixture::new().await;
            fixture.application.parks = parks;
            fixture.attempt(sandbox_row(&sandbox()), row.clone());
            let claim = fixture.claim(claimed()).await;
            let expected = if parks {
                Err((corrupt(), None))
            } else {
                Ok(true)
            };
            assert_eq!(claim, expected, "{row}");
        }
    }
    // An ended operation leaves Null. A narrow fence is the same fence.
    let mut ended = stored();
    ended.insert("op_lease", Bson::Null);
    assert_eq!(has_numbered_inspection_hold(&ended, PARKED), Ok(false));
    let mut narrow = stored();
    narrow.insert("op_lease", doc! {"op_id": "start-1", "op_fence": 4_i32});
    assert_eq!(has_numbered_inspection_hold(&narrow, PARKED), Ok(true));
}

#[tokio::test]
async fn an_exhausted_claim_names_its_reason() {
    let executing = Some((MajorOpKind::StartAgent, OpExecPhase::Executing));
    let start = ExhaustedClaim {
        waits_for_parent: true,
        only_parent_conflicts: true,
        status: AgentStatus::Starting,
        untouched: true,
        operation: executing,
    };
    assert!(start_waits_for_parent(start));
    let operation = |operation| ExhaustedClaim { operation, ..start };
    for other in [
        ExhaustedClaim {
            waits_for_parent: false,
            ..start
        },
        ExhaustedClaim {
            only_parent_conflicts: false,
            ..start
        },
        ExhaustedClaim {
            untouched: false,
            ..start
        },
        operation(None),
        operation(Some((
            MajorOpKind::StartAgent,
            OpExecPhase::FencingRollback,
        ))),
        operation(Some((MajorOpKind::StopAgent, OpExecPhase::Executing))),
    ] {
        assert!(!start_waits_for_parent(other), "{other:?}");
    }
    for status in [
        AgentStatus::Ready,
        AgentStatus::Working,
        AgentStatus::WaitingApproval,
        AgentStatus::Paused,
        AgentStatus::Stopping,
        AgentStatus::Stopped,
        AgentStatus::Restarting,
        AgentStatus::Deleting,
        AgentStatus::Failed,
        AgentStatus::Deleted,
    ] {
        let other = ExhaustedClaim { status, ..start };
        assert!(!start_waits_for_parent(other), "{status:?}");
    }

    // The start of an Agent that has no effect in any runtime yet.
    let mut starting = claimed();
    starting.status = AgentStatus::Starting;
    starting.origin = AgentOrigin::Lifecycle {
        operation_id: "create-1".into(),
    };
    starting.conversation.runtime_generation = None;
    starting.ready_at = None;
    let lease = ActiveOpLease::successor(
        None,
        "agent:agt_fixture:start".into(),
        MajorOpKind::StartAgent,
        "member".into(),
        1_794_000_000_000,
    );
    starting.hydrate_operation_lease(Some(lease.unwrap()));
    let waits = Detail::WorkspaceWaitParentFenceExhausted { revision: 5 };
    for (agent, waits_for_parent, detail) in [
        (starting.clone(), true, waits),
        (starting, false, Detail::RetryExhausted),
        (claimed(), true, Detail::RetryExhausted),
    ] {
        let mut fixture = Fixture::new().await;
        fixture.application.waits_for_parent = waits_for_parent;
        for _ in 0..5 {
            fixture.attempt(sandbox_row(&sandbox()), agent_row(&observed()));
            fixture.server.lock().unwrap().updates.push_back(aborted());
        }
        let result = fixture.claim(agent).await;
        unavailable(result, "writer claim exhausted its retry budget: ", detail);
        let sent = sent(&fixture.server);
        assert_eq!(
            sent.iter()
                .filter(|name| *name == "update sandboxes")
                .count(),
            5
        );
        assert!(!sent.iter().any(|name| name == CHILD));
    }

    // One conflict that is not on the parent, then a claim that succeeds.
    let fixture = Fixture::new().await;
    fixture.server.lock().unwrap().find("sandboxes", aborted());
    fixture.attempt(sandbox_row(&sandbox()), agent_row(&observed()));
    fixture.server.lock().unwrap().commits.push_back(aborted());
    fixture.attempt(sandbox_row(&sandbox()), agent_row(&observed()));
    assert_eq!(fixture.claim(claimed()).await, Ok(true));
}

#[tokio::test]
async fn an_uncertain_claim_needs_the_stored_agent() {
    let unknown = "writer claim commit remained unknown";
    for (time, stored, text) in [
        (Some(AT), Some(claimed()), None),
        (Some(AT), Some(observed()), Some(unknown)),
        (Some(AT), None, Some(unknown)),
        (
            None,
            Some(claimed()),
            Some("writer claim commit has no operation time"),
        ),
    ] {
        let fixture = Fixture::new().await;
        {
            let mut server = fixture.server.lock().unwrap();
            server.time = time;
            server.commits = std::iter::repeat_with(uncertain).take(30).collect();
        }
        fixture.attempt(sandbox_row(&sandbox()), agent_row(&observed()));
        if let Some(stored) = stored {
            let mut server = fixture.server.lock().unwrap();
            server.find("agents", page(vec![agent_row(&stored)]));
        }
        let result = fixture.claim(claimed()).await;
        match text {
            Some(text) => unavailable(result, text, Detail::Driver),
            None => assert_eq!(result, Ok(true)),
        }
        let sent = sent(&fixture.server);
        assert_eq!(sent.iter().filter(|name| *name == "aggregate").count(), 1);
        let last = if time.is_some() {
            CHILD
        } else {
            "commitTransaction"
        };
        assert_eq!(sent.last().unwrap(), last);
    }
}

#[test]
fn the_agent_is_selected_as_it_was_read() {
    for (term, path) in [
        (ClaimTerm::LastSequence, "last_seq"),
        (ClaimTerm::Title, "record.title"),
        (ClaimTerm::Absent("sidecar"), "sidecar"),
    ] {
        assert_eq!(claim_term_path(term), path);
    }
    assert_eq!(adoption_condition(false, Some(1)), AdoptionCondition::Free);
    assert_eq!(
        adoption_condition(true, Some(1)),
        AdoptionCondition::Same(1)
    );
    assert_eq!(
        adoption_condition(true, None::<u8>),
        AdoptionCondition::Absent
    );

    let marker = doc! {"state": "published"};
    let marked = doc! {MARKER: marker.clone()};
    let filter = |row: &Document, pending| {
        child_claim_filter(doc! {"_id": "agt"}, &claimed(), row, (MARKER, pending)).unwrap()
    };
    let free = doc! {
        "_id": "agt",
        "channel_reuse_cleanup_execution": {"$exists": false},
        "owned_workspace_cleanup_admission_v1": {"$exists": false},
        "last_seq": 9_i64,
        "record.title": "title",
    };
    assert_eq!(filter(&marked, false), free);
    let mut same = free.clone();
    same.insert(MARKER, marker);
    assert_eq!(filter(&marked, true), same);
    let mut absent = free;
    absent.insert(MARKER, doc! {"$exists": false});
    assert_eq!(filter(&doc! {}, true), absent);

    let mut untitled = claimed();
    untitled.title = None;
    let filter = child_claim_filter(doc! {}, &untitled, &doc! {}, (MARKER, false)).unwrap();
    assert_eq!(filter.get("record.title"), Some(&mongodb::bson::Bson::Null));
    untitled.conversation.last_seq = u64::MAX;
    let refused = child_claim_filter(doc! {}, &untitled, &doc! {}, (MARKER, false));
    assert!(matches!(refused, Err(SandboxStoreError::Corrupt(_))));
}

#[tokio::test]
async fn each_failed_step_keeps_its_detail() {
    let split = |error| match error {
        ClaimError::Domain(error) => (Some(error.store_error), error.detail),
        ClaimError::Driver(_, detail) => (None, Some(detail)),
    };
    let refusal = || Some(SandboxStoreError::Conflict);
    let domain = || TransactionLogError::Domain(SandboxStoreError::Conflict);
    let driver = || TransactionLogError::Driver(failure());
    let fence = |error| split(fence_error(error));
    assert_eq!(
        fence(FenceError::Domain(SandboxStoreError::Conflict)),
        (refusal(), None)
    );
    assert_eq!(
        fence(FenceError::Driver(failure())),
        (None, Some(Detail::Driver))
    );
    let custody = Some(Detail::PublicationCustody);
    assert_eq!(split(custody_error(domain())), (refusal(), custody));
    assert_eq!(split(custody_error(driver())), (None, custody));
    for detail in [Detail::Read, Detail::Driver] {
        assert_eq!(split(log_error(domain(), detail)), (refusal(), None));
        assert_eq!(split(log_error(driver(), detail)), (None, Some(detail)));
    }
    assert_eq!(
        split(ClaimError::read(failure())),
        (None, Some(Detail::Read))
    );

    let conflict = SandboxStoreError::Conflict;
    for (fault, refused, detail) in [
        (Fault::OpenTimeout, None, Some(Detail::Driver)),
        (Fault::OpenDriver, None, Some(Detail::Driver)),
        (Fault::EffectRead, None, Some(Detail::Read)),
        (Fault::EffectRefused, Some(conflict.clone()), None),
        (Fault::AdoptionRefused, Some(conflict), custody),
        (Fault::LogDriver, None, Some(Detail::Read)),
        (
            Fault::HintRefused,
            Some(SandboxStoreError::NotFound),
            Some(Detail::Read),
        ),
    ] {
        let mut fixture = Fixture::new().await;
        fixture.application.fault = Some(fault);
        fixture.attempt(sandbox_row(&sandbox()), agent_row(&observed()));
        let (error, given) = fixture.claim(claimed()).await.unwrap_err();
        assert_eq!(given, detail, "{fault:?}");
        match refused {
            Some(refused) => assert_eq!(error, refused, "{fault:?}"),
            None => assert!(
                matches!(error, SandboxStoreError::Unavailable(_)),
                "{fault:?}"
            ),
        }
    }

    // A refused read of the parent and of the Agent, and a refused commit.
    let fixture = Fixture::new().await;
    fixture.server.lock().unwrap().find("sandboxes", refused());
    unavailable(fixture.claim(claimed()).await, "refused", Detail::Read);
    let fixture = Fixture::new().await;
    fixture.attempt(sandbox_row(&sandbox()), agent_row(&observed()));
    fixture.server.lock().unwrap().commits.push_back(refused());
    unavailable(fixture.claim(claimed()).await, "refused", Detail::Driver);
}

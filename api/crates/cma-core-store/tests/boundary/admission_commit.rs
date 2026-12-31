//! An admission is repeated only after a known abort, and an unknown commit is read back.
use super::{
    admission_records::{created, receipt, unknown, written, Known, Rows},
    adoption_store::PeerLog,
    agent_admission::request,
    mongo_peer::{found, Peer},
    store_errors::every_store_error,
};
use cma_core_store::{
    agent_admission::{
        commit::{rules::*, *},
        records::{AdmissionReceipt, ReusedReceipt},
    },
    agent_admission_errors::ApplyError,
    agent_log_segments::{log_store::agent_database, transaction_scope::TransactionScope},
    transaction_terminal::publication::{publication_scope, PublicationFence},
};
use cma_kit_mongo::transactions::CommitResolution;
use futures_util::future::BoxFuture;
use layer2_core::{
    sandbox::store::{AgentAdmission, AgentAdmissionResult, SandboxStoreError},
    trigger_domain::LaunchInitiation,
    SandboxId,
};
use mongodb::{
    bson::{doc, Document, Timestamp},
    error::{Error, TRANSIENT_TRANSACTION_ERROR, UNKNOWN_TRANSACTION_COMMIT_RESULT},
    ClientSession,
};
use std::{
    collections::VecDeque,
    future::Future,
    sync::{Arc, Mutex},
};

const NONE: &[&str] = &[];
const TRANSIENT: &[&str] = &[TRANSIENT_TRANSACTION_ERROR];
const UNKNOWN: &[&str] = &[UNKNOWN_TRANSACTION_COMMIT_RESULT];
const BOTH: &[&str] = &[
    TRANSIENT_TRANSACTION_ERROR,
    UNKNOWN_TRANSACTION_COMMIT_RESULT,
];
const TIME: Timestamp = Timestamp {
    time: 4,
    increment: 1,
};

/// One answer of the peer: a success with this text, or a driver error with these labels.
#[derive(Clone, Copy)]
enum Answer {
    Good(&'static str),
    Error(&'static [&'static str]),
}
use Answer::{Error as Bad, Good};

fn labelled(labels: &[&str]) -> Document {
    doc! {
        "ok": 0, "code": 13_i32, "codeName": "Fixture", "errmsg": "fixture failure",
        "errorLabels": labels.to_vec(),
    }
}

async fn driver_error(labels: &'static [&'static str]) -> Error {
    let peer = Peer::start(move |_| Some(labelled(labels))).await;
    let database = peer.client.database("peer_fixture");
    let error = database.run_command(doc! {"ping": 1}).await.unwrap_err();
    for label in BOTH {
        assert_eq!(error.contains_label(*label), labels.contains(label));
    }
    error
}

impl AdmissionCommit for PeerLog {
    type Publication = Known;

    fn apply<'a>(
        &'a self,
        admission: &'a AgentAdmission,
        options: &'a AdmissionOptions,
        scope: &'a mut TransactionScope<'_>,
    ) -> BoxFuture<'a, Result<AdmissionReceipt<Known>, ApplyError>> {
        Box::pin(async move {
            let bodies = agent_database(self).collection::<Document>("body");
            let filter = doc! {
                "creation_key": &admission.creation_key,
                "reuse": options.reuse_existing,
                "catalogue": options.catalogue,
                "launch": options.initiation.as_ref().map(|launch| launch.launch_id().as_str()),
                "token": options.lifecycle_token.as_deref(),
            };
            let row = scope.find_one(&bodies, filter).await;
            let row = row.map_err(ApplyError::Driver)?.unwrap();
            let creation = created(admission);
            Ok(match row.get_str("body").unwrap() {
                "created" => AdmissionReceipt::Created(Box::new(receipt(false))),
                "existing" => AdmissionReceipt::Existing(Box::new(creation)),
                "reused" => AdmissionReceipt::Reused(Box::new(ReusedReceipt {
                    creation,
                    recorded: Known,
                })),
                "lost" => return Err(ApplyError::AgentDuplicate),
                _ => return Err(ApplyError::Domain(SandboxStoreError::Conflict)),
            })
        })
    }

    fn wait<T: Send + 'static>(
        &self,
        context: &'static str,
        read: impl Future<Output = T> + Send + 'static,
    ) -> impl Future<Output = Result<T, String>> + Send {
        let store = self.clone();
        async move {
            let waits = agent_database(&store).collection::<Document>("wait");
            let late = waits.find_one(doc! {"context": context}).await.unwrap();
            match late {
                Some(_) => Err("the bound ended".into()),
                None => Ok(read.await),
            }
        }
    }

    fn agent_admitted(&self, sandbox: &SandboxId) {
        assert_eq!(sandbox.as_str(), "sbx_lifecycle");
        self.woken.lock().unwrap().push("agent");
    }

    fn command_admitted(&self, sandbox: &SandboxId) {
        assert_eq!(sandbox.as_str(), "sbx_lifecycle");
        self.woken.lock().unwrap().push("command");
    }
}

/// What the peer answers. The last body, commit and fence repeat.
struct Script {
    bodies: Vec<Answer>,
    commits: Vec<Answer>,
    fences: Vec<Answer>,
    rows: Rows,
    /// Whether the replies name their operation time.
    timed: bool,
}

impl Script {
    fn new(bodies: &[Answer], commits: &[Answer], rows: Rows) -> Self {
        Self {
            bodies: bodies.to_vec(),
            commits: commits.to_vec(),
            fences: vec![Good("")],
            rows,
            timed: true,
        }
    }

    async fn peer(self) -> Peer {
        let queue = |answers: Vec<Answer>| Mutex::new(VecDeque::from(answers));
        let (bodies, commits) = (queue(self.bodies), queue(self.commits));
        let fences = queue(self.fences);
        let next = |answers: &Mutex<VecDeque<Answer>>| {
            let mut answers = answers.lock().unwrap();
            let first = answers[0];
            if answers.len() > 1 {
                answers.pop_front();
            }
            first
        };
        Peer::start(move |command| {
            let mut reply = match command.get_str("find") {
                Ok("body") => match next(&bodies) {
                    Good(body) => found(command, vec![doc! {"body": body}]).unwrap(),
                    Bad(labels) => labelled(labels),
                },
                Ok("fence") => match next(&fences) {
                    Good(_) => found(command, Vec::new()).unwrap(),
                    Bad(labels) => labelled(labels),
                },
                Ok(_) => return self.rows.answer(command),
                Err(_) if command.contains_key("commitTransaction") => match next(&commits) {
                    Good(_) => doc! {"ok": 1},
                    Bad(labels) => labelled(labels),
                },
                Err(_) => return None,
            };
            if self.timed {
                reply.insert("operationTime", TIME);
            }
            Some(reply)
        })
        .await
    }
}

struct Ended {
    answer: Result<AgentAdmissionResult, SandboxStoreError>,
    sent: Vec<Document>,
    woken: Vec<&'static str>,
}

impl Ended {
    /// The names of all commands, a find with its collection.
    fn steps(&self) -> Vec<&str> {
        let names = self.sent.iter().map(|command| {
            let name = command.keys().next().unwrap().as_str();
            command.get_str("find").unwrap_or(name)
        });
        names.collect()
    }

    fn count(&self, step: &str) -> usize {
        self.steps().iter().filter(|name| **name == step).count()
    }
}

fn plain() -> AdmissionOptions {
    AdmissionOptions {
        reuse_existing: false,
        catalogue: false,
        initiation: None,
        lifecycle_token: None,
    }
}

async fn run(script: Script, options: AdmissionOptions) -> Ended {
    let peer = script.peer().await;
    let store = PeerLog::new(&peer);
    let answer = admit_agent(&store, request(), options).await;
    let woken = store.woken.lock().unwrap().clone();
    Ended {
        answer,
        sent: peer.sent(),
        woken,
    }
}

fn unavailable(detail: &str) -> SandboxStoreError {
    SandboxStoreError::Unavailable(detail.into())
}

/// The refusal is unavailable and keeps the text of the driver error.
fn keeps_the_driver_text(answer: Result<AgentAdmissionResult, SandboxStoreError>) -> bool {
    matches!(answer, Err(SandboxStoreError::Unavailable(text)) if text.contains("fixture failure"))
}

#[tokio::test]
async fn every_result_of_the_body_has_its_step() {
    let driver = |labels| async move { Err(ApplyError::Driver(driver_error(labels).await)) };
    let results: Vec<(Result<u8, ApplyError>, &str)> = vec![
        (Ok(7), "commit 7"),
        (
            Err(ApplyError::Domain(SandboxStoreError::Conflict)),
            "refuse a conflict",
        ),
        (
            Err(ApplyError::Domain(SandboxStoreError::NotFound)),
            "refuse a missing row",
        ),
        (Err(ApplyError::AgentDuplicate), "replay"),
        (driver(NONE).await, "fail"),
        (driver(TRANSIENT).await, "repeat"),
        (driver(UNKNOWN).await, "unanswered"),
        (driver(BOTH).await, "unanswered"),
    ];
    for (result, expected) in results {
        let step = match applied_step(applied_facts(result)) {
            AppliedStep::Commit(7) => "commit 7",
            AppliedStep::Commit(_) => "commit another receipt",
            AppliedStep::Refuse(SandboxStoreError::Conflict) => "refuse a conflict",
            AppliedStep::Refuse(SandboxStoreError::NotFound) => "refuse a missing row",
            AppliedStep::Refuse(_) => "refuse something else",
            AppliedStep::Replay => "replay",
            AppliedStep::Unanswered => "unanswered",
            AppliedStep::Repeat(error) => {
                assert!(error.to_string().contains("fixture failure"));
                "repeat"
            }
            AppliedStep::Fail(error) => {
                assert!(error.to_string().contains("fixture failure"));
                "fail"
            }
        };
        assert_eq!(step, expected);
    }
}

#[test]
fn a_driver_error_is_repeated_only_when_nothing_was_stored() {
    let step = |unknown_commit, transient| {
        applied_step::<(), (), _>(Applied::Driver {
            error: "error",
            unknown_commit,
            transient,
        })
    };
    assert_eq!(step(false, false), AppliedStep::Fail("error"));
    assert_eq!(step(false, true), AppliedStep::Repeat("error"));
    assert_eq!(step(true, false), AppliedStep::Unanswered);
    assert_eq!(step(true, true), AppliedStep::Unanswered);
}

#[test]
fn only_a_known_abort_of_a_commit_is_repeated() {
    for (resolution, step) in [
        (CommitResolution::Committed, CommitStep::Answer),
        (CommitResolution::Retry(1), CommitStep::Repeat(1)),
        (CommitResolution::Unknown(2), CommitStep::ReadBack(2)),
        (CommitResolution::Failed(3), CommitStep::Fail(3)),
    ] {
        assert_eq!(commit_step(resolution), step);
    }
}

#[test]
fn a_missing_value_is_refused_with_its_reason() {
    assert_eq!(required(Some(7), "missing"), Ok(7));
    assert_eq!(required(None::<u8>, "missing"), Err("missing"));
    assert_eq!(stored_admission(7, true, "unknown"), Ok(7));
    assert_eq!(stored_admission(7, false, "unknown"), Err("unknown"));
}

#[tokio::test]
async fn every_result_of_the_body_ends_its_transaction() {
    let nothing = || Rows(Vec::new());
    let ended = run(
        Script::new(&[Good("refused")], &[Good("")], nothing()),
        plain(),
    )
    .await;
    assert_eq!(ended.steps(), ["body", "abortTransaction"]);
    assert_eq!(ended.answer, Err(SandboxStoreError::Conflict));

    let ended = run(Script::new(&[Bad(NONE)], &[Good("")], nothing()), plain()).await;
    assert_eq!(ended.steps(), ["body", "abortTransaction"]);
    assert!(keeps_the_driver_text(ended.answer));

    for labels in [UNKNOWN, BOTH] {
        let script = Script::new(&[Bad(labels)], &[Good("")], nothing());
        let ended = run(script, plain()).await;
        assert_eq!(ended.steps(), ["body", "abortTransaction"]);
        let detail = "Agent admission transaction outcome is unavailable";
        assert_eq!(ended.answer, Err(unavailable(detail)));
    }

    let script = Script::new(&[Bad(TRANSIENT), Good("created")], &[Good("")], nothing());
    let ended = run(script, plain()).await;
    let twice = ["body", "abortTransaction", "body", "commitTransaction"];
    assert_eq!(ended.steps(), twice);
    let stored = AgentAdmissionResult::Created(receipt(false).creation);
    assert_eq!(ended.answer, Ok(stored));
}

#[tokio::test]
async fn a_commit_is_repeated_only_after_a_known_abort() {
    let nothing = || Rows(Vec::new());
    let bodies = [Good("created")];
    let ended = run(
        Script::new(&bodies, &[Bad(TRANSIENT), Good("")], nothing()),
        plain(),
    )
    .await;
    let twice = ["body", "commitTransaction", "body", "commitTransaction"];
    assert_eq!(ended.steps(), twice);
    assert!(matches!(ended.answer, Ok(AgentAdmissionResult::Created(_))));

    let ended = run(Script::new(&bodies, &[Bad(NONE)], nothing()), plain()).await;
    assert_eq!(ended.steps(), ["body", "commitTransaction"]);
    assert!(keeps_the_driver_text(ended.answer));
}

#[tokio::test]
async fn a_lost_key_is_replayed_at_its_time() {
    let winner = created(&request());
    let rows = Rows::of(&winner);
    let script = |rows: &Rows| Script::new(&[Good("lost")], &[Good("")], rows.clone());

    let ended = run(script(&rows), plain()).await;
    let steps = ended.steps();
    assert_eq!(steps[..3], ["body", "abortTransaction", "wait"]);
    let context = ended.sent[2].get_document("filter").unwrap();
    assert_eq!(
        context,
        &doc! {"context": "agent admission duplicate replay"}
    );
    assert!(steps.len() > 3);
    for command in &ended.sent[3..] {
        let concern = command.get_document("readConcern").unwrap();
        assert_eq!(concern.get_timestamp("atClusterTime").ok(), Some(TIME));
    }
    assert_eq!(ended.answer, Ok(AgentAdmissionResult::Existing(winner)));

    let ended = run(script(&rows.without("agents")), plain()).await;
    assert_eq!(ended.answer, Err(SandboxStoreError::Duplicate));

    let mut late = rows.clone();
    late.0.push(("wait", doc! {"_id": "late"}));
    let ended = run(script(&late), plain()).await;
    assert_eq!(ended.steps(), ["body", "abortTransaction", "wait"]);
    assert_eq!(ended.answer, Err(unavailable("the bound ended")));

    let mut untimed = script(&rows);
    untimed.timed = false;
    let ended = run(untimed, plain()).await;
    assert_eq!(ended.steps(), ["body", "abortTransaction"]);
    let detail = "agent admission duplicate replay has no Mongo operation time";
    assert_eq!(ended.answer, Err(unavailable(detail)));
}

#[tokio::test]
async fn an_unknown_commit_is_read_back_and_never_repeated() {
    let new = receipt(false);
    let old = created(&request());
    let all = written(&new);
    let mut reused = Rows::of(&old);
    reused.0.push(("known_reuse", doc! {"_id": "publication"}));
    let lost = |context: &str, rows: Rows, missing: &str, answer: SandboxStoreError| {
        (context.to_owned(), rows.without(missing), Err(answer))
    };
    let new_result = Ok(AgentAdmissionResult::Created(new.creation.clone()));
    let old_result = || Ok(AgentAdmissionResult::Existing(old.clone()));
    let existing = unknown("existing Agent admission");
    let reuse = unknown("Agent reuse publication");
    let unresolved = unavailable("agent admission commit remained unknown: ");
    let cases = [
        (
            "created",
            ("agent admission commit".to_owned(), all.clone(), new_result),
        ),
        (
            "created",
            lost("agent admission commit", all, "sandbox_events", unresolved),
        ),
        (
            "existing",
            (
                "existing Agent admission commit".to_owned(),
                Rows::of(&old),
                old_result(),
            ),
        ),
        (
            "existing",
            lost(
                "existing Agent admission commit",
                Rows::of(&old),
                "agents",
                existing,
            ),
        ),
        (
            "reused",
            (
                "segmented Agent reuse".to_owned(),
                reused.clone(),
                old_result(),
            ),
        ),
        (
            "reused",
            lost("segmented Agent reuse", reused, "known_reuse", reuse),
        ),
    ];
    for (body, (context, rows, answer)) in cases {
        for late in [false, true] {
            let mut rows = rows.clone();
            if late {
                rows.0.push(("wait", doc! {"_id": "late"}));
            }
            let script = Script::new(&[Good(body)], &[Bad(UNKNOWN)], rows);
            let ended = run(script, plain()).await;
            // The commit itself is sent again, but the admission is not.
            assert_eq!(ended.count("body"), 1, "{body}");
            assert_eq!(ended.count("commitTransaction"), 5, "{body}");
            assert_eq!(ended.count("abortTransaction"), 0, "{body}");
            assert_eq!(ended.steps()[6], "wait");
            let wait = ended.sent[6].get_document("filter").unwrap();
            assert_eq!(wait.get_str("context").ok(), Some(context.as_str()));
            for command in &ended.sent[7..] {
                let concern = command.get_document("readConcern").unwrap();
                assert_eq!(concern.get_timestamp("atClusterTime").ok(), Some(TIME));
            }
            assert_eq!(ended.sent.len() > 7, !late);
            match (&ended.answer, &answer) {
                (Err(SandboxStoreError::Unavailable(text)), _) if late => {
                    assert!(text.starts_with("the bound ended"));
                    assert_eq!(text.contains("ambiguous commit: "), body == "created");
                    assert_eq!(text.contains("fixture failure"), body == "created");
                }
                (
                    Err(SandboxStoreError::Unavailable(text)),
                    Err(SandboxStoreError::Unavailable(start)),
                ) if body == "created" => {
                    assert!(text.starts_with(start) && text.contains("fixture failure"));
                }
                (found, expected) => assert_eq!(found, expected, "{body}"),
            }
        }
    }
}

/// A work fence that asks the peer whether the transaction may start.
struct AskedFence;

impl PublicationFence for AskedFence {
    fn fence<'a>(&'a self, session: &'a mut ClientSession) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let database = session.client().database("peer_fixture");
            let fences = database.collection::<Document>("fence");
            fences.find_one(doc! {}).session(session).await.map(|_| ())
        })
    }
}

#[tokio::test]
async fn a_start_is_repeated_only_after_a_transient_failure() {
    for (labels, admitted) in [(TRANSIENT, true), (NONE, false), (UNKNOWN, false)] {
        let mut script = Script::new(&[Good("created")], &[Good("")], Rows(Vec::new()));
        script.fences = vec![Bad(labels), Good("")];
        let ended = publication_scope(Arc::new(AskedFence), run(script, plain())).await;
        assert_eq!(ended.count("fence"), if admitted { 2 } else { 1 });
        assert_eq!(ended.count("body"), usize::from(admitted));
        if admitted {
            assert!(matches!(ended.answer, Ok(AgentAdmissionResult::Created(_))));
        } else {
            assert!(keeps_the_driver_text(ended.answer));
        }
    }
}

fn launch() -> LaunchInitiation {
    serde_json::from_value(serde_json::json!({
        "schema_version": 1,
        "launch_id": "lch_fixture",
        "trigger_id": "trg_fixture",
        "owner": "owner",
        "created_at": "2026-09-05T00:00:00Z",
        "command_fingerprint": "fingerprint",
        "actor": {"kind": "human", "subject": "owner"},
    }))
    .unwrap()
}

#[tokio::test]
async fn only_an_admission_that_stands_wakes_its_workers() {
    for (body, triggered, woken) in [
        ("created", false, vec!["agent"]),
        ("existing", false, vec!["agent"]),
        ("created", true, vec!["agent", "command"]),
        ("reused", true, vec!["agent", "command"]),
        ("refused", false, vec![]),
        ("refused", true, vec![]),
    ] {
        let options = AdmissionOptions {
            initiation: triggered.then(launch),
            ..plain()
        };
        let script = Script::new(&[Good(body)], &[Good("")], Rows(Vec::new()));
        let ended = run(script, options).await;
        assert_eq!(ended.woken, woken, "{body}");
        assert_eq!(ended.answer.is_ok(), body != "refused");
    }
    for (admitted, triggered) in [(false, false), (false, true), (true, false), (true, true)] {
        let wakes = admission_wakes(admitted, triggered);
        assert_eq!(wakes.agent, admitted);
        assert_eq!(wakes.command, admitted && triggered);
    }
}

#[tokio::test]
async fn the_body_gets_the_options_of_its_caller() {
    for (reuse_existing, catalogue) in [(true, false), (false, true)] {
        let options = AdmissionOptions {
            reuse_existing,
            catalogue,
            initiation: Some(launch()),
            lifecycle_token: Some("claim".into()),
        };
        let script = Script::new(&[Good("created")], &[Good("")], Rows(Vec::new()));
        let ended = run(script, options).await;
        let filter = ended.sent[0].get_document("filter").unwrap();
        assert_eq!(filter.get_bool("reuse").ok(), Some(reuse_existing));
        assert_eq!(filter.get_bool("catalogue").ok(), Some(catalogue));
        assert_eq!(filter.get_str("launch").ok(), Some("lch_fixture"));
        assert_eq!(filter.get_str("token").ok(), Some("claim"));
    }
}

#[test]
fn every_end_has_its_name() {
    let new = AgentAdmissionResult::Created(created(&request()));
    let old = AgentAdmissionResult::Existing(created(&request()));
    assert_eq!(outcome(&Ok(new)), "created");
    assert_eq!(outcome(&Ok(old)), "existing");
    for (name, error) in every_store_error() {
        let refused = name == "FirstMessageAttributionInvalid";
        let end = if refused { "refused" } else { "unconfirmed" };
        assert_eq!(outcome(&Err(error)), end, "{name}");
    }
}

#[test]
fn a_used_budget_names_its_last_error() {
    let text = "agent admission transaction exhausted its retry budget: ";
    let last = exhausted(Some("last error".into()));
    assert_eq!(last, unavailable(&format!("{text}last error")));
    let none = exhausted(None);
    assert_eq!(none, unavailable(&format!("{text}no driver result")));
}

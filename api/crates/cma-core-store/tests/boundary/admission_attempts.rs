use std::sync::Mutex;
use std::time::{Duration, Instant};

use cma_core_store::sandbox_storage::admission_attempts::rules::{
    admission_attempt_end, admission_attempt_terms, admission_commit_step, first_health_request,
    prepared_lease_pause, read_back_source, refused_admission_step, serving_lane, settled_commit,
    AdmissionAttempt, AdmissionCommit, AdmissionStep, AttemptEnd, AttemptedAdmission,
    ReadBackSource, RefusedAdmission, SettledCommit, StoredAdmission,
};
use cma_core_store::sandbox_storage::admission_attempts::{
    AdmissionError, AdmissionParts, AdmissionReceipt, AdmissionRows, HitProof, PreparedHit,
};
use cma_core_store::sandbox_storage::event_records::event_document;
use cma_core_store::CoreStore;
use cma_kit_mongo::transactions::CommitResolution;
use futures_util::future::BoxFuture;
use layer2_core::ids::SandboxId;
use layer2_core::profiles::{content_digest, EnvironmentVariable};
use layer2_core::sandbox::store::{
    SandboxAdmission, SandboxAdmissionName, SandboxAdmissionReplay, SandboxAdmissionResult,
    SandboxStoreError,
};
use layer2_core::sandbox::{Sandbox, SandboxEvent, SandboxEventKind, SandboxOrigin, SandboxStatus};
use layer2_core::warm_pool::WarmPoolLane;
use mongodb::{
    bson::{doc, Document},
    error::Error,
    Client, Collection,
};

use super::scripted_server::{accepted, failure, found, matched, server, Commands};

const NOW: &str = "2026-01-01T00:00:00Z";

type Reply = Result<AdmissionReceipt, AdmissionError<usize>>;

/// The application. It writes one row in each transaction and then answers as the test says.
struct App {
    client: Client,
    reply: Box<dyn Fn(AdmissionAttempt, usize) -> Reply + Send + Sync>,
    attempts: Mutex<Vec<AdmissionAttempt>>,
    health: Mutex<Vec<usize>>,
    hits: Mutex<Vec<PreparedHit>>,
}

const ROWS: AdmissionRows = AdmissionRows {
    replay: |row| {
        let admitted = admission(stored_sandbox(row)?);
        SandboxAdmissionReplay::new(
            admitted.sandbox,
            admitted.name,
            admitted.admission_fingerprint,
        )
    },
    sandbox: stored_sandbox,
};

fn stored_sandbox(row: &Document) -> Result<Sandbox, SandboxStoreError> {
    let record = row.get("record").expect("a record").clone();
    mongodb::bson::deserialize_from_bson(record)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

fn sandbox_row(sandbox: &Sandbox) -> Document {
    doc! { "_id": sandbox.id.as_str(), "record": mongodb::bson::serialize_to_bson(sandbox).unwrap() }
}

fn parts(app: &App) -> AdmissionParts<'_, App, usize> {
    AdmissionParts {
        store: app,
        apply: |app, _, session, attempt| {
            Box::pin(async move {
                let number = {
                    let mut attempts = app.attempts.lock().unwrap();
                    attempts.push(attempt);
                    attempts.len()
                };
                let rows: Collection<Document> =
                    app.client.database("fixture").collection("writes");
                let write = rows.update_one(doc! { "_id": 1 }, doc! { "$inc": { "fence": 1 } });
                write
                    .session(session)
                    .await
                    .map_err(AdmissionError::Driver)?;
                (app.reply)(attempt, number)
            })
        },
        request_health: |app, due| app.health.lock().unwrap().push(due),
        prepared_hit: |app, hit| app.hits.lock().unwrap().push(hit),
        rows: ROWS,
    }
}

fn lifecycle() -> SandboxOrigin {
    SandboxOrigin::Lifecycle {
        operation_id: "op-one".into(),
    }
}

/// A Sandbox that is about to be created.
fn sandbox(origin: SandboxOrigin) -> Sandbox {
    let mut sandbox = super::legacy_receipts::sandbox("sbx_one");
    sandbox.origin = origin;
    sandbox.status = SandboxStatus::Provisioning;
    sandbox.retired_at = None;
    sandbox.credential.delivered = false;
    sandbox.profile.digest = content_digest(&sandbox.profile.content).unwrap();
    sandbox
}

fn admission(sandbox: Sandbox) -> SandboxAdmission {
    let name = SandboxAdmissionName::Exact(sandbox.name.clone());
    SandboxAdmission::new(sandbox, name, 1, NOW.into()).unwrap()
}

fn created_event(sandbox: &Sandbox) -> SandboxEvent {
    SandboxEvent {
        sandbox_id: sandbox.id.clone(),
        seq: 1,
        appended_at: NOW.into(),
        kind: SandboxEventKind::Created,
    }
}

fn created(sandbox: &Sandbox, prepared_outcome: &'static str) -> AdmissionReceipt {
    AdmissionReceipt::Created {
        sandbox: sandbox.clone(),
        event: created_event(sandbox),
        prepared_outcome,
    }
}

/// A server that answers every command well. The given answer may replace a reply.
async fn store(
    answer: impl Fn(&str, &str) -> Option<Document> + Send + Sync + 'static,
    reply: impl Fn(AdmissionAttempt, usize) -> Reply + Send + Sync + 'static,
) -> (CoreStore, App, Commands) {
    let (client, commands) = server(move |name, command| {
        let target = command.get_str(name).unwrap_or_default();
        answer(name, target).unwrap_or_else(|| match name {
            "find" => found([]),
            "update" => matched(1),
            _ => accepted(),
        })
    })
    .await;
    let app = App {
        client: client.clone(),
        reply: Box::new(reply),
        attempts: Mutex::default(),
        health: Mutex::default(),
        hits: Mutex::default(),
    };
    let store = CoreStore::new(client.database("admission_fixture"));
    (store, app, commands)
}

/// The reads and the ends of the transactions, in order.
fn traffic(commands: &Commands) -> Vec<String> {
    let commands = commands.lock().unwrap();
    let steps = commands.iter().filter_map(|command| {
        let (name, target) = command.iter().next().unwrap();
        match name.as_str() {
            "find" => Some(format!("find {}", target.as_str().unwrap())),
            "commitTransaction" => Some("commit".into()),
            "abortTransaction" => Some("abort".into()),
            _ => None,
        }
    });
    steps.collect()
}

fn unavailable<T: std::fmt::Debug>(result: Result<T, SandboxStoreError>) -> String {
    match result {
        Err(SandboxStoreError::Unavailable(text)) => text,
        other => panic!("expected an unavailable store, got {other:?}"),
    }
}

/// The application calls the admission in boxed futures that move between threads.
#[test]
fn an_admission_can_move_between_threads() {
    fn admitted<'a>(
        store: &'a CoreStore,
        admission: &'a SandboxAdmission,
        parts: &'a AdmissionParts<'a, App, usize>,
    ) -> BoxFuture<'a, Result<SandboxAdmissionResult, SandboxStoreError>> {
        Box::pin(store.commit_sandbox_admission(admission, parts))
    }
    let _ = admitted;
}

#[test]
fn only_a_written_admission_is_committed() {
    type Attempted = AttemptedAdmission<u8, &'static str>;
    let refused = |abort, error| AttemptEnd::Refused { abort, error };
    for (attempted, end) in [
        (Attempted::NotStarted("down"), refused(false, "down")),
        (Attempted::Refused("limit"), refused(true, "limit")),
        (Attempted::Written(1), AttemptEnd::Commit(1)),
    ] {
        assert_eq!(admission_attempt_end(attempted), end);
    }
}

#[test]
fn only_own_rows_confirm_a_receipt() {
    let own = SettledCommit::Created {
        stored: 1,
        receipt: "own",
    };
    for (read, settled) in [
        (Some(StoredAdmission::Own(1)), own),
        (Some(StoredAdmission::Other(2)), SettledCommit::Existing(2)),
        (None, SettledCommit::Unknown("silent")),
    ] {
        assert_eq!(settled_commit(read, "own", "silent"), settled);
    }
}

#[test]
fn a_stored_origin_answers_before_the_written_rows() {
    for (stored, written, source) in [
        (Some(1), Some('w'), ReadBackSource::Stored(1)),
        (Some(1), None, ReadBackSource::Stored(1)),
        (None, Some('w'), ReadBackSource::Written('w')),
        (None, None, ReadBackSource::Nothing),
    ] {
        assert_eq!(read_back_source(stored, written), source);
    }
}

#[test]
fn the_machine_lane_serves_a_machine() {
    let lanes = [true, false].map(|machine| serving_lane(machine, "machine", "agent"));
    assert_eq!(lanes, ["machine", "agent"]);
}

#[test]
fn only_a_repeatable_error_loses_an_attempt() {
    type Refused = RefusedAdmission<&'static str, &'static str, u8>;
    let cases: [(Refused, AdmissionStep<_, _, _>); 7] = [
        (Refused::Repeat("asked"), AdmissionStep::Again("asked")),
        (Refused::Refused("limit"), AdmissionStep::Finish("limit")),
        (Refused::Duplicate, AdmissionStep::Replay),
        (Refused::LeaseBusy(Some(3)), AdmissionStep::Wait(Some(3))),
        (Refused::LeaseBusy(None), AdmissionStep::Wait(None)),
        (
            Refused::Driver {
                transient: true,
                error: "lost",
            },
            AdmissionStep::Again("lost"),
        ),
        (
            Refused::Driver {
                transient: false,
                error: "down",
            },
            AdmissionStep::Unavailable("down"),
        ),
    ];
    for (refused, step) in cases {
        assert_eq!(refused_admission_step(refused), step);
    }
}

#[test]
fn one_admission_asks_for_one_health_proof() {
    assert_eq!(first_health_request(Some(7), false), Some(7));
    assert_eq!(first_health_request(Some(7), true), None);
    assert_eq!(first_health_request::<u8>(None, false), None);
}

#[test]
fn only_an_early_attempt_waits_for_a_lease() {
    for (elapsed, wait) in [(0, true), (2_499_999_999, true), (2_500_000_000, false)] {
        for (failures, retrying) in [(0, false), (1, true), (31, true)] {
            let attempt = admission_attempt_terms(elapsed, failures);
            let expected = AdmissionAttempt {
                wait_for_prepared_lease: wait,
                retrying,
            };
            assert_eq!(attempt, expected, "{elapsed} {failures}");
        }
    }
    assert!(!admission_attempt_terms(u64::MAX, 0).wait_for_prepared_lease);
}

#[test]
fn a_lease_is_waited_for_until_the_time_is_over() {
    for (elapsed, pause) in [
        (0, 50_000_000),
        (2_450_000_000, 50_000_000),
        (2_450_000_001, 49_999_999),
        (2_499_999_999, 1),
        (2_500_000_000, 0),
        (u64::MAX, 0),
    ] {
        assert_eq!(prepared_lease_pause(elapsed), pause, "{elapsed}");
    }
}

#[test]
fn a_commit_without_a_reply_is_read_back() {
    let steps = [
        (CommitResolution::Committed, AdmissionCommit::Created),
        (
            CommitResolution::Retry("lost"),
            AdmissionCommit::Again("lost"),
        ),
        (
            CommitResolution::Unknown("silent"),
            AdmissionCommit::ReadBack("silent"),
        ),
        (
            CommitResolution::Failed("down"),
            AdmissionCommit::Unavailable("down"),
        ),
    ];
    for (resolution, step) in steps {
        assert_eq!(admission_commit_step(resolution), step);
    }
}

#[tokio::test]
async fn a_stored_admission_is_answered_and_hands_its_prepared_sandbox_over() {
    let mut machine = sandbox(lifecycle());
    machine.profile.content.environment_variables = vec![EnvironmentVariable {
        name: "CMA_MACHINE_INCLUDED".into(),
        value: "1".into(),
    }];
    machine.profile.digest = content_digest(&machine.profile.content).unwrap();
    for (admitted, outcome, lane) in [
        (sandbox(lifecycle()), "hit", Some(WarmPoolLane::Agent)),
        (machine, "hit", Some(WarmPoolLane::Machine)),
        (sandbox(lifecycle()), "miss_disabled", None),
        (sandbox(SandboxOrigin::Manual), "hit", None),
    ] {
        let receipt = admitted.clone();
        let (store, app, commands) =
            store(|_, _| None, move |_, _| Ok(created(&receipt, outcome))).await;
        let result = store
            .commit_sandbox_admission(&admission(admitted.clone()), &parts(&app))
            .await;
        assert_eq!(result, Ok(SandboxAdmissionResult::Created(admitted)));
        assert_eq!(traffic(&commands), ["commit"]);
        let expected = lane.map(|lane| PreparedHit {
            operation_id: "op-one".into(),
            reservation_id: "sbx_one".into(),
            sandbox_id: "sbx_one".into(),
            lane,
            proof: HitProof::Confirmed,
        });
        assert_eq!(*app.hits.lock().unwrap(), Vec::from_iter(expected));
        let first = admission_attempt_terms(0, 0);
        assert_eq!(*app.attempts.lock().unwrap(), [first]);
    }
    // A Sandbox that was stored before is answered too. It hands nothing over.
    let known = sandbox(lifecycle());
    let receipt = known.clone();
    let reply = move |_, _| Ok(AdmissionReceipt::Existing(receipt.clone()));
    let (store, app, _) = store(|_, _| None, reply).await;
    let result = store
        .commit_sandbox_admission(&admission(known.clone()), &parts(&app))
        .await;
    assert_eq!(result, Ok(SandboxAdmissionResult::Existing(known)));
    assert!(app.hits.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_lost_attempt_is_aborted_and_repeated_at_most_32_times() {
    let request = admission(sandbox(lifecycle()));
    let again = |_, _| Err(AdmissionError::Retry(Error::custom("fixture")));
    let (always, app, commands) = store(|_, _| None, again).await;
    let result = always
        .commit_sandbox_admission(&request, &parts(&app))
        .await;
    let text = unavailable(result);
    let budget = "sandbox admission exhausted its retry budget: ";
    let last = text.strip_prefix(budget).expect(&text);
    assert!(!last.is_empty() && last != "no driver result", "{text}");
    let attempts = app.attempts.lock().unwrap().clone();
    let retrying: Vec<_> = attempts.iter().map(|attempt| attempt.retrying).collect();
    assert_eq!((retrying.len(), retrying[0]), (32, false));
    assert!(retrying[1..].iter().all(|retrying| *retrying));
    assert_eq!(traffic(&commands), ["abort"; 32]);
    // An error that the driver calls transient and a commit that stored nothing are lost too.
    for lost in ["update", "commitTransaction"] {
        let left = Mutex::new(2);
        let answer = move |name: &str, _: &str| {
            let mut left = left.lock().unwrap();
            let fails = name == lost && *left > 0;
            *left -= usize::from(fails);
            fails.then(|| failure(112, true))
        };
        let sandbox = request.sandbox.clone();
        let (store, app, _) = store(answer, move |_, _| Ok(created(&sandbox, "hit"))).await;
        let result = store.commit_sandbox_admission(&request, &parts(&app)).await;
        assert!(matches!(result, Ok(SandboxAdmissionResult::Created(_))));
        assert_eq!(app.attempts.lock().unwrap().len(), 3, "{lost}");
        assert_eq!(app.hits.lock().unwrap().len(), 1, "{lost}");
    }
}

/// This test takes the two and a half seconds that an admission may wait.
#[tokio::test]
async fn an_admission_waits_for_a_busy_lease_and_asks_once_for_its_health() {
    let request = admission(sandbox(lifecycle()));
    let sandbox = request.sandbox.clone();
    let reply = move |attempt: AdmissionAttempt, number| {
        if attempt.wait_for_prepared_lease {
            // The first answer names no Sandbox whose proof is due.
            return Err(AdmissionError::PreparedLeaseBusy(
                (number > 1).then_some(number),
            ));
        }
        Ok(created(&sandbox, "miss_lease_busy"))
    };
    let (store, app, commands) = store(|_, _| None, reply).await;
    let started = Instant::now();
    let result = store.commit_sandbox_admission(&request, &parts(&app)).await;
    assert!(matches!(result, Ok(SandboxAdmissionResult::Created(_))));
    assert!(started.elapsed() >= Duration::from_millis(2_500));
    assert_eq!(*app.health.lock().unwrap(), [2]);
    // Waiting is no failure. It can take more looks than an admission may lose attempts.
    let attempts = app.attempts.lock().unwrap();
    assert!(attempts.iter().all(|attempt| !attempt.retrying));
    let (last, waits) = attempts.split_last().unwrap();
    assert!(!last.wait_for_prepared_lease);
    assert!(waits.len() >= 2 && waits.iter().all(|wait| wait.wait_for_prepared_lease));
    let steps = traffic(&commands);
    assert_eq!(steps.len(), waits.len() + 1);
    assert!(steps[..waits.len()].iter().all(|step| step == "abort"));
}

#[tokio::test]
async fn every_other_end_keeps_its_error() {
    let request = admission(sandbox(lifecycle()));
    let refuse = |_, _| Err(AdmissionError::Domain(SandboxStoreError::Conflict));
    let (refused, app, commands) = store(|_, _| None, refuse).await;
    let result = refused
        .commit_sandbox_admission(&request, &parts(&app))
        .await;
    assert_eq!(result, Err(SandboxStoreError::Conflict));
    assert_eq!(traffic(&commands), ["abort"]);
    // A driver error without the label is not repeated, before the commit and at the commit.
    for (failed, end) in [("update", "abort"), ("commitTransaction", "commit")] {
        let answer = move |name: &str, _: &str| (name == failed).then(|| failure(8, false));
        let sandbox = request.sandbox.clone();
        let (store, app, commands) = store(answer, move |_, _| Ok(created(&sandbox, "hit"))).await;
        let text = unavailable(store.commit_sandbox_admission(&request, &parts(&app)).await);
        assert!(text.contains("fixture"), "{text}");
        assert_eq!(app.attempts.lock().unwrap().len(), 1);
        assert_eq!(traffic(&commands).last().unwrap(), end);
        assert!(app.hits.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn a_taken_identity_is_answered_by_the_stored_admission() {
    let request = admission(sandbox(lifecycle()));
    let duplicate = |_, _| Err(AdmissionError::Duplicate);
    let (empty, app, commands) = store(|_, _| None, duplicate).await;
    let result = empty.commit_sandbox_admission(&request, &parts(&app)).await;
    assert_eq!(result, Err(SandboxStoreError::Duplicate));
    assert_eq!(traffic(&commands), ["abort", "find sandboxes"]);

    let mut winner = request.sandbox.clone();
    winner.id = SandboxId("sbx_winner".into());
    let row = sandbox_row(&winner);
    let stored = move |name: &str, _: &str| (name == "find").then(|| found([row.clone()]));
    let (taken, app, _) = store(stored, duplicate).await;
    let result = taken.commit_sandbox_admission(&request, &parts(&app)).await;
    assert_eq!(result, Ok(SandboxAdmissionResult::Existing(winner)));
    assert!(app.hits.lock().unwrap().is_empty());
}

/// What the rows of a read-back prove for a commit that got no reply.
enum Proof {
    Created,
    Existing,
    Nothing,
}

#[tokio::test]
async fn a_commit_without_a_reply_is_settled_by_the_stored_rows() {
    let trigger = SandboxOrigin::Trigger {
        launch_id: "launch-one".into(),
    };
    let mut other = sandbox(lifecycle());
    other.id = SandboxId("sbx_winner".into());
    let mut late = created_event(&other);
    late.sandbox_id = SandboxId("sbx_one".into());
    late.appended_at = "2026-01-01T00:01:00Z".into();
    let manual = sandbox(SandboxOrigin::Manual);
    let mut changed = manual.clone();
    changed.last_activity_at = "2026-01-01T00:01:00Z".into();
    let own = |origin: &SandboxOrigin| Some(sandbox(origin.clone()));
    let event = Some(created_event(&manual));
    // The origin, the stored Sandbox, its stored event and what they prove.
    for (origin, row, event, proof) in [
        (
            lifecycle(),
            own(&lifecycle()),
            event.clone(),
            Proof::Created,
        ),
        (
            lifecycle(),
            own(&lifecycle()),
            Some(late.clone()),
            Proof::Nothing,
        ),
        (lifecycle(), own(&lifecycle()), None, Proof::Nothing),
        (lifecycle(), Some(other), None, Proof::Existing),
        (lifecycle(), None, None, Proof::Nothing),
        (
            trigger.clone(),
            own(&trigger),
            event.clone(),
            Proof::Created,
        ),
        (
            SandboxOrigin::Manual,
            Some(manual.clone()),
            event.clone(),
            Proof::Created,
        ),
        (
            SandboxOrigin::Manual,
            Some(manual),
            Some(late),
            Proof::Nothing,
        ),
        (SandboxOrigin::Manual, Some(changed), event, Proof::Nothing),
        (SandboxOrigin::Manual, None, None, Proof::Nothing),
    ] {
        let request = admission(sandbox(origin.clone()));
        let sandbox_rows = row.as_ref().map(sandbox_row);
        let event_rows = event.map(|event| event_document(&event).unwrap());
        let answer = move |name: &str, target: &str| match (name, target) {
            ("commitTransaction", _) => Some(doc! {
                "ok": 0, "code": 8, "codeName": "Fixture", "errmsg": "fixture",
                "errorLabels": ["UnknownTransactionCommitResult"],
            }),
            ("find", "sandboxes") => Some(found(sandbox_rows.clone())),
            ("find", "sandbox_events") => Some(found(event_rows.clone())),
            _ => None,
        };
        let sandbox = request.sandbox.clone();
        let (store, app, _) = store(answer, move |_, _| Ok(created(&sandbox, "hit"))).await;
        let result = store.commit_sandbox_admission(&request, &parts(&app)).await;
        // The write is never repeated.
        assert_eq!(app.attempts.lock().unwrap().len(), 1);
        let hits = app.hits.lock().unwrap();
        match proof {
            Proof::Created => {
                assert_eq!(result, Ok(SandboxAdmissionResult::Created(row.unwrap())));
                let own = origin == lifecycle();
                assert_eq!(hits.len(), usize::from(own));
                assert!(hits.iter().all(|hit| hit.proof == HitProof::Reconciled));
            }
            Proof::Existing => {
                assert_eq!(result, Ok(SandboxAdmissionResult::Existing(row.unwrap())));
                assert!(hits.is_empty());
            }
            Proof::Nothing => {
                let text = unavailable(result);
                let unknown = "sandbox admission commit remained unknown: ";
                assert!(text.starts_with(unknown), "{text}");
                assert!(hits.is_empty());
            }
        }
    }
    // An attempt that wrote no row of its own is not proved by an empty store.
    let (store, _, _) = store(|_, _| None, |_, _| unreachable!()).await;
    let request = admission(sandbox(SandboxOrigin::Manual));
    let receipt = AdmissionReceipt::Existing(request.sandbox.clone());
    let read = store.reconcile_sandbox_admission(&request, &receipt, ROWS);
    assert_eq!(read.await, Ok(None));
}

#[tokio::test]
async fn a_stored_admission_is_counted_with_its_labels() {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let _recording = metrics::set_default_local_recorder(&recorder);
    let trigger = SandboxOrigin::Trigger {
        launch_id: "launch-one".into(),
    };
    for (origin, outcome) in [
        (lifecycle(), Some("hit")),
        (trigger, Some("miss_disabled")),
        (SandboxOrigin::Manual, None),
    ] {
        let request = admission(sandbox(origin));
        let sandbox = request.sandbox.clone();
        let reply = move |_, _| {
            Ok(match outcome {
                Some(outcome) => created(&sandbox, outcome),
                None => AdmissionReceipt::Existing(sandbox.clone()),
            })
        };
        let (store, app, _) = store(|_, _| None, reply).await;
        let result = store.commit_sandbox_admission(&request, &parts(&app)).await;
        assert!(result.is_ok());
    }
    let text = recorder.handle().render();
    for (outcome, origin) in [
        ("hit", "lifecycle"),
        ("miss_disabled", "trigger"),
        ("replay", "manual"),
    ] {
        let labels = format!("{{outcome=\"{outcome}\",class=\"plain\",origin=\"{origin}\"}} 1");
        let count = format!("cma_native_prepared_admissions_total{labels}");
        let seconds = format!("cma_native_prepared_admission_seconds_count{labels}");
        assert!(text.contains(&count) && text.contains(&seconds), "{text}");
    }
}

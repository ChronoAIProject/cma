use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Duration;

use cma_core_store::account_fence::AccountDeletionFence;
use cma_core_store::creation_coverage::CreationCoverage;
use cma_core_store::creation_legacy::{
    LegacyCreation, LegacyGap, LegacyOperation, LegacyOutcome, LegacyRefusal, LegacyRequest,
    WireAlgorithm,
};
use cma_core_store::creation_requests::{
    failure_label,
    rules::{
        absence_gap, admission_end, admission_lease, admission_period, admitted_operation,
        attempt_answer, direct_progress, lookup_route, operation_name, operation_progress,
        own_bootstrap, owner_day, proof_answer, refusal_confirmation, refusal_evidence,
        refusal_work, stored_proof, validation_route, AbsenceSeen, AdmissionFailure,
        AdmissionLease, AdmissionSeen, AdmittedProof, AttemptEnd, CreationOutcome, CreationPeriod,
        CreationRefusal, CreationStart, CreationState, FoundProof, LookupFacts, LookupRoute,
        OriginalRequest, ProofAnswer, ProofFacts, ProofRow, RefusalSeen, RefusalWork, RequestScope,
        StatusRow, StoredProof, ValidationRoute,
    },
    status_row, AdmittedOperation, CreationRequest, CreationRequests, StoredCode,
};
use cma_core_store::creation_startup::COLLECTION;
use cma_kit_mongo::transactions::CommitResolution;
use layer2_core::account_deletion::subject_hash;
use layer2_core::sandbox::store::CreationFence;
use layer2_core::{StoreError, SubjectId};
use mongodb::{
    bson::{doc, serialize_to_document, DateTime, Document},
    error::Error,
    ClientSession, Collection, Database,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::scripted_server::{accepted, failure, found, matched, server, Commands};

const RECORD: &str = "record";
const GENERATION: &str = "0123456789abcdef0123456789abcdef";
const OPERATION: &str = "fedcba9876543210fedcba9876543210";
const EPOCH: &str = "2026-12";
const DAY: i64 = 20_000;
const CLOCK: i64 = 1_728_000_000_000;
use CreationRefusal::{Conflict, Forbidden, Invalid, Unavailable};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Code {
    CreationFailed,
    CreationExpired,
}

const FAILED: StoredCode<Code> = StoredCode {
    code: Code::CreationFailed,
    text: "creation_failed",
};

struct Accounts(bool);

#[async_trait::async_trait]
impl AccountDeletionFence for Accounts {
    async fn fence_subject_in_session(
        &self,
        _: &Database,
        _: &SubjectId,
        _: &mut ClientSession,
    ) -> Result<bool, Error> {
        Ok(self.0)
    }
}

fn hash(fields: &[&str]) -> String {
    format!("{:x}", Sha256::digest(fields.join("\n")))
}

struct Store {
    database: Database,
    records: Collection<Document>,
    accounts: Accounts,
    commands: Commands,
}

/// Answers every command that reads, writes or ends a transaction in this order.
async fn store(answers: Vec<(&'static str, Document)>) -> Store {
    let answers = Mutex::new(VecDeque::from(answers));
    let (client, commands) = server(move |name, command| match name {
        "aggregate" => found([]),
        "endSessions" | "abortTransaction" => accepted(),
        _ => {
            let next = answers.lock().unwrap().pop_front();
            let (expected, answer) = next.unwrap_or_else(|| panic!("no command: {command}"));
            assert_eq!(name, expected);
            answer
        }
    })
    .await;
    let database = client.database("requests");
    Store {
        records: database.collection(COLLECTION),
        database,
        accounts: Accounts(false),
        commands,
    }
}

impl Store {
    fn requests(&self) -> CreationRequests<'_> {
        CreationRequests {
            coverage: CreationCoverage {
                database: &self.database,
                records: &self.records,
                deployment: "fixture",
                epoch: EPOCH,
                first_day: DAY - 3,
                held: false,
                contain_documents: false,
                io_budget: Duration::from_secs(5),
                driver_error: |_| StoreError::Unavailable("lost".into()),
                damaged_row: |_, _| panic!("no row is damaged"),
            },
            legacy: LegacyCreation {
                claims: "claims",
                operations: "lifecycles",
                custody: false,
                io_budget: Duration::from_secs(5),
                work_version: |_| Ok(()),
            },
            accounts: &self.accounts,
            deletions: "deletions",
            hash,
        }
    }

    /// The commands after the handshake, without the barrier read and the end of a session.
    fn sent(&self) -> Vec<Document> {
        let commands = self.commands.lock().unwrap();
        let ends = ["aggregate", "endSessions"];
        let kept = commands
            .iter()
            .filter(|command| !ends.contains(&command.keys().next().unwrap().as_str()));
        kept.cloned().collect()
    }

    fn names(&self) -> Vec<String> {
        let sent = self.sent();
        sent.iter()
            .map(|command| command.keys().next().unwrap().clone())
            .collect()
    }
}

fn owner() -> SubjectId {
    SubjectId("owner".into())
}

fn request(owner: &SubjectId, operation: LegacyOperation) -> CreationRequest<'_> {
    CreationRequest {
        operation,
        owner,
        deployment: "fixture",
        key: "key",
        record_id: RECORD.into(),
        identity: "identity".into(),
        period: Ok(Some(CreationPeriod {
            epoch: EPOCH,
            day: DAY,
        })),
    }
}

fn asked<'a>(claim_id: Option<&'a str>, operation_id: Option<&'a str>) -> LegacyRequest<'a> {
    LegacyRequest {
        operation: LegacyOperation::Sandbox,
        algorithm: WireAlgorithm::Nyxid,
        owner: "owner",
        key: "key",
        deployment: "fixture",
        wire_digest: "digest",
        claim_id,
        operation_id,
    }
}

/// A stored proof with this state, in the fields and the order of the stored row.
fn proof(operation: &str, operation_id: Option<&str>, state: Document) -> Document {
    let mut row = doc! {
        "_id": RECORD, "document_schema_version": 1_i64, "owner": "owner", "deployment": "fixture",
        "operation": operation, "epoch": EPOCH, "day": DAY, "identity": "identity",
        "generation": GENERATION, "lease_until": DateTime::from_millis(CLOCK + 120_000),
    };
    if let Some(id) = operation_id {
        row.insert("operation_id", id);
    }
    row.insert("state", state);
    row
}

fn pending() -> Document {
    doc! {"kind": "pending"}
}

fn admitted_clock() -> Document {
    doc! {"ok": 1, "value": {"_id": "coverage", "admission_clock": DateTime::from_millis(CLOCK)}}
}

fn generation() -> String {
    hash(&["cma-creation-generation-v1", RECORD, &CLOCK.to_string()])[..32].to_owned()
}

/// The reads and writes of a first admission. The proof and the last deletion are absent.
fn admission() -> Vec<(&'static str, Document)> {
    vec![
        ("find", found([])),
        ("find", found([])),
        ("findAndModify", admitted_clock()),
        ("insert", matched(1)),
    ]
}

fn commit() -> (&'static str, Document) {
    ("commitTransaction", accepted())
}

#[test]
fn a_proof_is_stored_under_the_name_of_its_operation() {
    assert_eq!(operation_name(LegacyOperation::Sandbox), "sandbox");
    assert_eq!(
        operation_name(LegacyOperation::AgentBootstrap),
        "agent_bootstrap"
    );
}

#[test]
fn a_proof_is_readable_only_with_the_facts_of_its_request() {
    let asked = ProofFacts {
        deployment: "fixture",
        operation: "sandbox",
        epoch: EPOCH,
        day: DAY,
        identity: "identity",
    };
    let exact = StoredProof {
        version: 1,
        facts: asked,
        generation: GENERATION,
        operation_id: None,
    };
    let answer = |change: fn(&mut StoredProof<'static>)| {
        let mut stored = exact;
        change(&mut stored);
        stored_proof(stored, asked, 1)
    };
    assert_eq!(answer(|_| ()), Ok(()));
    assert_eq!(answer(|row| row.operation_id = Some(OPERATION)), Ok(()));
    assert_eq!(answer(|row| row.facts.identity = "other"), Err(Conflict));
    let changes: [fn(&mut StoredProof<'static>); 8] = [
        |row| row.version = 2,
        |row| row.facts.deployment = "other",
        |row| row.facts.operation = "agent_bootstrap",
        |row| row.facts.epoch = "2026-11",
        |row| row.facts.day = DAY + 1,
        |row| row.facts.day = DAY - 1,
        |row| row.generation = &GENERATION[1..],
        |row| row.operation_id = Some("operation"),
    ];
    for change in changes {
        assert_eq!(answer(change), Err(Unavailable));
        // A row that cannot be read is never compared with the identity.
        let mut stored = exact;
        change(&mut stored);
        stored.facts.identity = "other";
        assert_eq!(stored_proof(stored, asked, 1), Err(Unavailable));
    }
}

#[test]
fn a_key_is_admitted_only_in_the_configured_epoch() {
    let key = CreationPeriod {
        epoch: EPOCH,
        day: DAY,
    };
    assert_eq!(admission_period(Ok(Some(key)), EPOCH), Ok(Some(key)));
    assert_eq!(admission_period(Ok(Some(key)), "2027-01"), Ok(None));
    assert_eq!(admission_period(Ok(None), EPOCH), Err(Invalid));
    for refusal in [Invalid, Conflict] {
        assert_eq!(admission_period(Err(refusal), EPOCH), Err(refusal));
    }
}

#[tokio::test]
async fn every_read_can_end_an_admission() {
    let end = admission_end::<()>;
    assert_eq!(end(AdmissionSeen::Proof(None)), None);
    assert_eq!(end(AdmissionSeen::Account { erasing: false }), None);
    assert_eq!(end(AdmissionSeen::OwnerDay { covered: true }), None);

    // Each end stops the reads. Only then the transaction is committed or aborted.
    let owner = owner();
    let bootstrap = request(&owner, LegacyOperation::AgentBootstrap);
    let row = proof("agent_bootstrap", Some(OPERATION), pending());
    let known = store(vec![("find", found([row])), commit()]).await;
    let existing = CreationStart::Existing {
        operation_id: Some(OPERATION.into()),
    };
    assert_eq!(
        known.requests().begin::<Code>(&bootstrap).await,
        Ok(existing)
    );

    let mut erasing = store(vec![("find", found([]))]).await;
    erasing.accounts = Accounts(true);
    let answer = erasing.requests().begin::<Code>(&bootstrap).await;
    assert_eq!(answer, Err(Forbidden));
    assert_eq!(erasing.names(), ["find", "abortTransaction"]);

    let deletion = doc! {"_id": "deletion", "document_schema_version": 1_i64, "status": "requested",
    "requested_at": "2024-10-04T00:00:00Z"};
    let covered = store(vec![
        ("find", found([])),
        ("find", found([deletion])),
        commit(),
    ])
    .await;
    let answer = covered.requests().begin::<Code>(&bootstrap).await;
    assert_eq!(answer, Ok(CreationStart::Closed));
    let read = &covered.sent()[1];
    assert_eq!(read.get_str("find").unwrap(), "deletions");
    let filter = doc! {"subject_hash": subject_hash(&owner)};
    assert_eq!(read.get_document("filter").unwrap(), &filter);
    assert_eq!(
        read.get_document("sort").unwrap(),
        &doc! {"requested_at": -1_i32}
    );
}

#[tokio::test]
async fn a_new_proof_has_a_lease_of_two_minutes() {
    assert_eq!(admission_lease(None), None);
    for (admitted_ms, until_ms) in [
        (0, 120_000),
        (CLOCK, CLOCK + 120_000),
        (i64::MAX - 120_000, i64::MAX),
        (i64::MAX, i64::MAX),
    ] {
        let lease = AdmissionLease {
            admitted_ms,
            until_ms,
        };
        assert_eq!(admission_lease(Some(admitted_ms)), Some(lease));
    }
    // A day that the certificate does not admit writes nothing.
    let owner = owner();
    let closed = store(vec![
        ("find", found([])),
        ("find", found([])),
        ("findAndModify", doc! {"ok": 1, "value": null}),
        commit(),
    ])
    .await;
    let request = request(&owner, LegacyOperation::Sandbox);
    let answer = closed.requests().begin::<Code>(&request).await;
    assert_eq!(answer, Ok(CreationStart::Closed));
}

#[tokio::test]
async fn the_first_admission_writes_one_pending_proof() {
    let store = store([admission(), vec![commit()]].concat()).await;
    let owner = owner();
    let request = request(&owner, LegacyOperation::AgentBootstrap);
    let fence = CreationFence {
        record_id: RECORD.into(),
        generation: generation(),
        epoch: EPOCH.into(),
        lifecycle_lease: None,
    };
    let answer = store.requests().begin::<Code>(&request).await;
    assert_eq!(answer, Ok(CreationStart::Acquired(fence)));
    let sent = store.sent();
    let mut row = proof("agent_bootstrap", None, pending());
    row.insert("generation", generation());
    let written = sent[3].get_array("documents").unwrap();
    // The stored row keeps the fields and their order.
    assert_eq!(written, &[row.into()]);
    let filter = doc! {"_id": RECORD, "owner": "owner"};
    assert_eq!(sent[0].get_document("filter").unwrap(), &filter);
    // Every command belongs to one transaction.
    let transaction = |command: &Document| {
        (
            command.get_document("lsid").cloned().ok(),
            command.get_i64("txnNumber").ok(),
        )
    };
    let first = transaction(&sent[0]);
    assert!(first.0.is_some() && first.1.is_some());
    assert!(sent.iter().all(|command| transaction(command) == first));
}

#[test]
fn only_a_confirmed_commit_ends_an_attempt_with_its_result() {
    type End = AttemptEnd<u8, &'static str>;
    let sent = |resolution| attempt_answer(AttemptEnd::Sent(5_u8, resolution));
    assert_eq!(sent(CommitResolution::Committed), Ok(Some(5)));
    assert_eq!(sent(CommitResolution::Retry("lost")), Ok(None));
    assert_eq!(sent(CommitResolution::Unknown("lost")), Err(Unavailable));
    assert_eq!(sent(CommitResolution::Failed("lost")), Err(Unavailable));
    let failed = |transient, failure| attempt_answer(End::Failed { transient, failure });
    let driver = || AdmissionFailure::Driver("lost");
    assert_eq!(failed(Some(true), driver()), Ok(None));
    assert_eq!(failed(Some(false), driver()), Err(Unavailable));
    for refusal in [Invalid, Conflict, Forbidden, Unavailable] {
        let kept = failed(None, AdmissionFailure::Refused(refusal));
        assert_eq!(kept, Err(refusal));
    }
}

#[test]
fn a_refusal_has_no_driver_label() {
    let refused = AdmissionFailure::from(Forbidden);
    assert_eq!(failure_label(&refused), None);
    let driver = AdmissionFailure::from(Error::custom("fixture"));
    assert_eq!(failure_label(&driver), Some(false));
}

#[tokio::test]
async fn a_lost_admission_is_repeated_four_times() {
    let owner = owner();
    let request = request(&owner, LegacyOperation::Sandbox);
    let lost = || {
        let mut answers = admission();
        answers[2].1 = failure(112, true);
        answers.truncate(3);
        answers
    };
    let all = store([lost(), lost(), lost(), lost()].concat()).await;
    let answer = all.requests().begin::<Code>(&request).await;
    assert_eq!(answer, Err(Unavailable));
    let aborts = all.names();
    let aborts = aborts.iter().filter(|name| *name == "abortTransaction");
    assert_eq!(aborts.count(), 4);

    let third = store([lost(), lost(), admission(), vec![commit()]].concat()).await;
    let answer = third.requests().begin::<Code>(&request).await;
    assert!(matches!(answer, Ok(CreationStart::Acquired(_))));

    // A failure that the driver does not repeat ends the admission at once.
    let mut answers = admission();
    answers[3].1 = failure(11_000, false);
    let once = store(answers).await;
    let answer = once.requests().begin::<Code>(&request).await;
    assert_eq!(answer, Err(Unavailable));

    // A read of the proof is never repeated, even with the label.
    let unread = store(vec![("find", failure(112, true))]).await;
    let answer = unread.requests().begin::<Code>(&request).await;
    assert_eq!(answer, Err(Unavailable));
}

#[test]
fn only_an_own_bootstrap_has_an_operation() {
    let bootstrap = LegacyOperation::AgentBootstrap;
    assert!(own_bootstrap(scope(bootstrap, "fixture")));
    assert!(!own_bootstrap(scope(bootstrap, "other")));
    assert!(!own_bootstrap(scope(LegacyOperation::Sandbox, "fixture")));
}

fn scope(operation: LegacyOperation, deployment: &str) -> RequestScope<'_> {
    RequestScope {
        operation,
        deployment,
        configured: "fixture",
    }
}

fn first_operation(payload_differs: Result<bool, CreationRefusal>) -> AdmittedOperation {
    AdmittedOperation {
        deployment: "fixture".into(),
        fence: CreationFence {
            record_id: RECORD.into(),
            generation: GENERATION.into(),
            epoch: EPOCH.into(),
            lifecycle_lease: None,
        },
        period: Some((EPOCH.into(), DAY)),
        identity: "identity".into(),
        payload_differs,
    }
}

#[tokio::test]
async fn an_operation_is_trusted_only_with_every_fact_of_its_proof() {
    let stored = AdmittedProof {
        record_id: RECORD,
        deployment: "fixture",
        generation: GENERATION,
        epoch: EPOCH,
        day: DAY,
        operation_id: OPERATION,
        identity: "identity",
    };
    let period = |epoch, day| Some(CreationPeriod { epoch, day });
    let exact = OriginalRequest {
        deployment: "fixture",
        record_id: RECORD,
        generation: GENERATION,
        epoch: EPOCH,
        period: period(EPOCH, DAY),
        identity: "identity",
    };
    assert!(admitted_operation(stored, exact));
    let other = |change: fn(&mut OriginalRequest<'static>)| {
        let mut original = exact;
        change(&mut original);
        admitted_operation(stored, original)
    };
    assert!(!other(|row| row.deployment = "other"));
    assert!(!other(|row| row.record_id = "other"));
    assert!(!other(|row| row.generation = OPERATION));
    assert!(!other(|row| row.epoch = "2026-11"));
    assert!(!other(|row| row.identity = "other"));
    assert!(!other(|row| row.period = None));
    for original in [period("2026-11", DAY), period(EPOCH, DAY + 1)] {
        assert!(!admitted_operation(
            stored,
            OriginalRequest {
                period: original,
                ..exact
            }
        ));
    }
    let short = |mut proof: AdmittedProof<'static>| {
        proof.operation_id = &OPERATION[1..];
        admitted_operation(proof, exact)
    };
    assert!(!short(stored));

    let owner = owner();
    let bootstrap = request(&owner, LegacyOperation::AgentBootstrap);
    let linked = || proof("agent_bootstrap", Some(OPERATION), pending());
    let reads = || {
        vec![
            ("find", found([linked()])),
            ("find", found([doc! {"_id": OPERATION}])),
        ]
    };
    for differs in [Ok(true), Ok(false), Err(Unavailable)] {
        let store = store(reads()).await;
        let answer = store
            .requests()
            .admitted_payload_differs::<Code>(&bootstrap, |row| {
                assert_eq!(row, doc! {"_id": OPERATION});
                Ok(Some(first_operation(differs)))
            })
            .await;
        assert_eq!(answer, differs);
        let sent = store.sent();
        let named = |command: &Document| {
            let rows = command.get_str("find").unwrap().to_owned();
            (rows, command.get_document("filter").unwrap().clone())
        };
        let filter = doc! {"_id": RECORD, "owner": "owner", "deployment": "fixture",
        "operation": "agent_bootstrap", "document_schema_version": 1_i64};
        assert_eq!(named(&sent[0]), (COLLECTION.to_owned(), filter));
        let filter = doc! {"_id": OPERATION, "owner": "owner", "key": "key", "document_schema_version": 1_i64};
        assert_eq!(named(&sent[1]), ("lifecycles".to_owned(), filter));
    }
    // An operation of another proof says nothing, not even that its payload cannot be read.
    let foreign = store(reads()).await;
    let answer = foreign
        .requests()
        .admitted_payload_differs::<Code>(&bootstrap, |_| {
            let mut operation = first_operation(Err(Unavailable));
            operation.fence.generation = OPERATION.into();
            Ok(Some(operation))
        })
        .await;
    assert_eq!(answer, Ok(false));
    // Without a proof, a named operation or a stored operation there is no other payload.
    let unread = |_| -> Result<Option<AdmittedOperation>, CreationRefusal> {
        panic!("no operation is read")
    };
    let unlinked = proof("agent_bootstrap", None, pending());
    for answers in [
        vec![("find", found([]))],
        vec![("find", found([unlinked]))],
        vec![("find", found([linked()])), ("find", found([]))],
    ] {
        let store = store(answers).await;
        let answer = store
            .requests()
            .admitted_payload_differs::<Code>(&bootstrap, unread)
            .await;
        assert_eq!(answer, Ok(false));
    }
    let store = store(Vec::new()).await;
    let sandbox = request(&owner, LegacyOperation::Sandbox);
    let answer = store
        .requests()
        .admitted_payload_differs::<Code>(&sandbox, unread)
        .await;
    assert_eq!(answer, Ok(false));
}

#[tokio::test]
async fn a_refusal_is_settled_only_in_the_configured_epoch() {
    let key = CreationPeriod {
        epoch: EPOCH,
        day: DAY,
    };
    let own = scope(LegacyOperation::AgentBootstrap, "fixture");
    let route =
        |enabled, own, configured| validation_route(enabled, own, Ok(Some(key)), configured);
    assert_eq!(route(true, own, EPOCH), Ok(ValidationRoute::Settle(key)));
    assert_eq!(
        route(true, own, "2027-01"),
        Ok(ValidationRoute::Confirm(key))
    );
    assert_eq!(route(false, own, EPOCH), Err(Conflict));
    for other in [
        scope(LegacyOperation::AgentBootstrap, "other"),
        scope(LegacyOperation::Sandbox, "fixture"),
    ] {
        assert_eq!(route(true, other, EPOCH), Err(Conflict));
    }
    assert_eq!(validation_route(true, own, Ok(None), EPOCH), Err(Invalid));
    // The gate is checked before the key.
    let broken = validation_route(false, own, Err(Invalid), EPOCH);
    assert_eq!(broken, Err(Conflict));
    assert_eq!(
        validation_route(true, own, Err(Invalid), EPOCH),
        Err(Invalid)
    );

    // A retired epoch reads one snapshot and writes nothing. An open proof is a conflict there.
    let owner = owner();
    let mut retired = request(&owner, LegacyOperation::AgentBootstrap);
    retired.period = Ok(Some(CreationPeriod {
        epoch: "2026-11",
        day: DAY,
    }));
    let details = doc! {"_id": "validation:record", "document_schema_version": 1_i64, "owner": "owner",
    "identity": "identity", "generation": GENERATION, "problem": {"kind": "fixture"}};
    let refused = doc! {"kind": "refused", "code": "creation_failed"};
    for (state, settled) in [(refused, Ok(())), (pending(), Err(Conflict))] {
        let mut row = proof("agent_bootstrap", None, state);
        row.insert("epoch", "2026-11");
        let store = store(vec![
            ("find", found([row])),
            ("find", found([details.clone()])),
        ])
        .await;
        let problem = doc! {"kind": "fixture"};
        let answer = store
            .requests()
            .settle_validation(true, &retired, &problem, FAILED)
            .await;
        assert_eq!(answer, settled);
        let sent = store.sent();
        assert_eq!(sent.len(), if settled.is_ok() { 2 } else { 1 });
        for command in &sent {
            let concern = command.get_document("readConcern").unwrap();
            assert_eq!(concern.get_str("level").unwrap(), "snapshot");
            assert!(!command.contains_key("txnNumber"));
        }
    }
}

#[tokio::test]
async fn a_refusal_follows_the_admission_of_its_key() {
    let work = refusal_work;
    assert_eq!(work(CreationStart::Acquired(7)), Ok(RefusalWork::Write(7)));
    let existing = CreationStart::Existing { operation_id: None };
    assert_eq!(work(existing), Ok(RefusalWork::Confirm));
    assert_eq!(work(CreationStart::Closed), Err(Conflict));

    // A closed day aborts the settlement.
    let owner = owner();
    let request = request(&owner, LegacyOperation::AgentBootstrap);
    let store = store(vec![
        ("find", found([])),
        ("find", found([])),
        ("findAndModify", doc! {"ok": 1, "value": null}),
    ])
    .await;
    let answer = store
        .requests()
        .settle_validation(true, &request, &doc! {}, FAILED)
        .await;
    assert_eq!(answer, Err(Conflict));
    assert_eq!(store.names().last().unwrap(), "abortTransaction");
}

#[tokio::test]
async fn a_new_refusal_is_stored_with_its_details() {
    let written = [
        admission(),
        vec![("update", matched(1)), ("insert", matched(1)), commit()],
    ];
    let store = store(written.concat()).await;
    let owner = owner();
    let request = request(&owner, LegacyOperation::AgentBootstrap);
    #[derive(Serialize)]
    struct Problem {
        kind: &'static str,
        field: Option<&'static str>,
    }
    let problem = Problem {
        kind: "task_template",
        field: None,
    };
    let answer = store
        .requests()
        .settle_validation(true, &request, &problem, FAILED)
        .await;
    assert_eq!(answer, Ok(()));
    let sent = store.sent();
    let update = sent[4].get_array("updates").unwrap()[0]
        .as_document()
        .unwrap();
    let filter = update.get_document("q").unwrap();
    assert_eq!(filter.get_str("_id").unwrap(), RECORD);
    assert_eq!(filter.get_str("generation").unwrap(), generation());
    assert_eq!(
        update.get_document("u").unwrap(),
        &doc! {"$set": {"state": {"kind": "refused", "code": "creation_failed"}}}
    );
    let details = doc! {
        "_id": "validation:record", "document_schema_version": 1_i64, "owner": "owner",
        "identity": "identity", "generation": generation(),
        "problem": serialize_to_document(&problem).unwrap(),
    };
    assert_eq!(sent[5].get_array("documents").unwrap(), &[details.into()]);
}

#[tokio::test]
async fn only_the_same_direct_refusal_confirms() {
    let confirm = |state, linked, unsettled| {
        let found = Some(FoundProof {
            ids: 7,
            state,
            linked,
        });
        refusal_confirmation(found, unsettled, |code| *code == Code::CreationFailed)
    };
    let refused = |code| CreationState::Refused { code };
    for unsettled in [Conflict, Unavailable] {
        let missing = refusal_confirmation::<u8, Code>(None, unsettled, |_| true);
        assert_eq!(missing, Err(unsettled));
        assert_eq!(
            confirm(CreationState::Pending, false, unsettled),
            Err(unsettled)
        );
        let same = refused(Code::CreationFailed);
        assert_eq!(confirm(same, false, unsettled), Ok(7));
        for (state, linked) in [
            (refused(Code::CreationFailed), true),
            (refused(Code::CreationExpired), false),
            (
                CreationState::Created {
                    sandbox_id: "sbx_a".into(),
                },
                false,
            ),
        ] {
            assert_eq!(confirm(state, linked, unsettled), Err(Conflict));
        }
    }

    // In a transaction an open proof is not settled yet.
    let owner = owner();
    let request = request(&owner, LegacyOperation::AgentBootstrap);
    let row = || found([proof("agent_bootstrap", None, pending())]);
    let store = store(vec![("find", row()), ("find", row())]).await;
    let answer = store
        .requests()
        .settle_validation(true, &request, &doc! {}, FAILED)
        .await;
    assert_eq!(answer, Err(Unavailable));
}

#[tokio::test]
async fn a_lost_refusal_and_other_details_have_their_own_answer() {
    assert_eq!(refusal_evidence(RefusalSeen::Written(true)), Ok(()));
    assert_eq!(refusal_evidence(RefusalSeen::Details(true)), Ok(()));
    let lost = refusal_evidence(RefusalSeen::Written(false));
    assert_eq!(lost, Err(Unavailable));
    let other = refusal_evidence(RefusalSeen::Details(false));
    assert_eq!(other, Err(Conflict));

    let owner = owner();
    let request = request(&owner, LegacyOperation::AgentBootstrap);
    let problem = doc! {"kind": "fixture"};
    let details = doc! {"_id": "validation:record", "document_schema_version": 1_i64, "owner": "owner",
    "identity": "identity", "generation": GENERATION, "problem": problem.clone()};
    let mut changed = details.clone();
    changed.insert("problem", doc! {"kind": "other"});
    let row = || {
        let refused = doc! {"kind": "refused", "code": "creation_failed"};
        found([proof("agent_bootstrap", None, refused)])
    };
    for (saved, settled) in [
        (vec![details], Ok(())),
        (vec![changed], Err(Conflict)),
        (vec![], Err(Conflict)),
    ] {
        let mut answers = vec![("find", row()), ("find", row()), ("find", found(saved))];
        if settled.is_ok() {
            answers.push(commit());
        }
        let store = store(answers).await;
        let answer = store
            .requests()
            .settle_validation(true, &request, &problem, FAILED)
            .await;
        assert_eq!(answer, settled);
        let filter = doc! {"_id": "validation:record", "owner": "owner"};
        assert_eq!(store.sent()[2].get_document("filter").unwrap(), &filter);
    }
    // A proof that no longer waits takes no refusal and gets no details.
    let store = store([admission(), vec![("update", matched(0))]].concat()).await;
    let answer = store
        .requests()
        .settle_validation(true, &request, &problem, FAILED)
        .await;
    assert_eq!(answer, Err(Unavailable));
    assert_eq!(store.names().last().unwrap(), "abortTransaction");
}

async fn looked_up(
    request: &CreationRequest<'_>,
    asked: LegacyRequest<'_>,
    answers: Vec<(&'static str, Document)>,
) -> (Result<CreationOutcome<Code>, CreationRefusal>, Store) {
    let store = store(answers).await;
    let answer = store.requests().lookup(request, asked).await;
    (answer, store)
}

#[tokio::test]
async fn the_key_decides_where_a_lookup_reads() {
    let key = CreationPeriod {
        epoch: EPOCH,
        day: DAY,
    };
    assert_eq!(lookup_route(Ok(Some(key))), Ok(LookupRoute::Proof(key)));
    assert_eq!(lookup_route(Ok(None)), Ok(LookupRoute::Legacy));
    let owner = owner();
    let mut old = request(&owner, LegacyOperation::Sandbox);
    old.period = Err(Conflict);
    let (answer, store) = looked_up(&old, asked(None, None), Vec::new()).await;
    assert_eq!(answer, Err(Conflict));
    assert!(store.sent().is_empty());
    old.period = Ok(None);
    let (answer, _) = looked_up(&old, asked(None, None), Vec::new()).await;
    // The custody of the old claims is off in this fixture.
    let gap = CreationOutcome::Unknown(LegacyGap::CoverageUnavailable);
    assert_eq!(answer, Ok(gap));
}

#[test]
fn the_old_rows_answer_in_the_same_words() {
    type Words = CreationOutcome<Code>;
    let gap = Words::from(LegacyOutcome::Gap(LegacyGap::GenerationAmbiguous));
    assert_eq!(gap, Words::Unknown(LegacyGap::GenerationAmbiguous));
    for operation_id in [None, Some("operation".to_owned())] {
        let progress = Words::from(LegacyOutcome::InProgress {
            operation_id: operation_id.clone(),
        });
        assert_eq!(
            progress,
            Words::InProgress {
                operation_id: operation_id.clone()
            }
        );
        let created = Words::from(LegacyOutcome::Created {
            reference: "claim".into(),
            sandbox_id: "sbx_a".into(),
            operation_id: operation_id.clone(),
        });
        assert_eq!(
            created,
            Words::Created {
                generation: "claim".into(),
                sandbox_id: "sbx_a".into(),
                operation_id,
            }
        );
    }
    assert_eq!(CreationRefusal::from(LegacyRefusal::Conflict), Conflict);
    assert_eq!(
        CreationRefusal::from(LegacyRefusal::Unavailable),
        Unavailable
    );
}

#[tokio::test]
async fn a_lookup_reads_one_snapshot() {
    let owner = owner();
    let request = request(&owner, LegacyOperation::Sandbox);
    let absent = vec![
        ("find", found([])),
        ("find", found([])),
        (
            "find",
            found([doc! {"_id": "coverage", "first_day": DAY - 3, "closed_day": DAY}]),
        ),
        ("find", found([])),
    ];
    let (answer, store) = looked_up(&request, asked(None, None), absent).await;
    let never = CreationOutcome::NeverReceived {
        epoch: EPOCH.into(),
        day: DAY,
    };
    assert_eq!(answer, Ok(never));
    let sent = store.sent();
    let session = sent[0].get_document("lsid").unwrap();
    for command in &sent {
        assert_eq!(command.get_document("lsid").unwrap(), session);
        let concern = command.get_document("readConcern").unwrap();
        assert_eq!(concern.get_str("level").unwrap(), "snapshot");
    }
}

#[tokio::test]
async fn a_stored_proof_is_checked_before_it_answers() {
    let owner = owner();
    let request = request(&owner, LegacyOperation::Sandbox);
    let created = doc! {"kind": "created", "sandbox_id": "sbx_a"};
    let row = proof("sandbox", None, created);
    let read = |row: Document| looked_up(&request, asked(None, None), vec![("find", found([row]))]);
    let answer = read(row.clone()).await.0;
    let exact = CreationOutcome::Created {
        generation: GENERATION.into(),
        sandbox_id: "sbx_a".into(),
        operation_id: None,
    };
    assert_eq!(answer, Ok(exact));
    let with = |name: &str, value: mongodb::bson::Bson| {
        let mut row = row.clone();
        row.insert(name, value);
        row
    };
    assert_eq!(
        read(with("identity", "other".into())).await.0,
        Err(Conflict)
    );
    for (name, value) in [
        ("document_schema_version", 2_i64.into()),
        ("deployment", "other".into()),
        ("operation", "agent_bootstrap".into()),
        ("operation", "a later operation".into()),
        ("epoch", "2026-11".into()),
        ("day", (DAY + 1).into()),
        ("generation", "short".into()),
        ("operation_id", "short".into()),
        ("unknown", 1_i32.into()),
        (
            "state",
            doc! {"kind": "refused", "code": "a later code"}.into(),
        ),
        ("lease_until", "text".into()),
    ] {
        assert_eq!(read(with(name, value)).await.0, Err(Unavailable), "{name}");
    }
}

/// The answer of the old code to a proof that was read, in the order of its checks.
fn old_answer(
    state: &CreationState<Code>,
    linked: Option<&str>,
    lookup: LookupFacts<'_>,
) -> Result<&'static str, CreationRefusal> {
    if lookup.claim.is_some()
        || lookup
            .requested
            .is_some_and(|requested| linked != Some(requested))
    {
        return Err(Conflict);
    }
    let sandbox = lookup.operation == LegacyOperation::Sandbox;
    match state {
        CreationState::Created { sandbox_id }
            if sandbox_id.len() > 4
                && sandbox_id.starts_with("sbx_")
                && (sandbox || linked.is_some()) =>
        {
            Ok("created")
        }
        CreationState::Created { .. } => Err(Unavailable),
        CreationState::Refused { .. } => Ok("refused"),
        CreationState::Pending if lookup.epoch == lookup.configured => {
            Ok(if linked.is_some() { "linked" } else { "direct" })
        }
        CreationState::Pending => Ok("retired"),
    }
}

#[test]
fn a_proof_answers_only_its_own_request() {
    let states: [fn() -> CreationState<Code>; 4] = [
        || CreationState::Pending,
        || CreationState::Refused {
            code: Code::CreationExpired,
        },
        || CreationState::Created {
            sandbox_id: "sbx_a".into(),
        },
        || CreationState::Created {
            sandbox_id: "sbx_".into(),
        },
    ];
    let named = [None, Some(OPERATION), Some(GENERATION)];
    let mut seen = std::collections::BTreeSet::new();
    for (state, linked, requested) in states.iter().flat_map(|state| {
        let pairs = named[..2].iter().flat_map(|linked| {
            let requested = named.iter();
            requested.map(move |requested| (*linked, *requested))
        });
        pairs.map(move |(linked, requested)| (state, linked, requested))
    }) {
        for claim in [None, Some("claim")] {
            for operation in [LegacyOperation::Sandbox, LegacyOperation::AgentBootstrap] {
                for configured in [EPOCH, "2027-01"] {
                    let lookup = LookupFacts {
                        operation,
                        claim,
                        requested,
                        epoch: EPOCH,
                        configured,
                    };
                    let row = ProofRow {
                        generation: GENERATION.into(),
                        operation_id: linked.map(str::to_owned),
                        state: state(),
                    };
                    let operation_id = linked.map(str::to_owned);
                    let answer = proof_answer(row, lookup).map(|answer| match answer {
                        ProofAnswer::Linked(id) => {
                            assert_eq!(Some(id), operation_id);
                            "linked"
                        }
                        ProofAnswer::Direct => "direct",
                        ProofAnswer::Final(CreationOutcome::Unknown(gap)) => {
                            assert_eq!(gap, LegacyGap::CoverageUnavailable);
                            "retired"
                        }
                        ProofAnswer::Final(CreationOutcome::Created {
                            generation,
                            sandbox_id,
                            operation_id: id,
                        }) => {
                            assert_eq!(
                                (generation.as_str(), sandbox_id.as_str()),
                                (GENERATION, "sbx_a")
                            );
                            assert_eq!(id, operation_id);
                            "created"
                        }
                        ProofAnswer::Final(CreationOutcome::Refused {
                            generation,
                            code,
                            operation_id: id,
                        }) => {
                            assert_eq!(
                                (generation.as_str(), code),
                                (GENERATION, Code::CreationExpired)
                            );
                            assert_eq!(id, operation_id);
                            "refused"
                        }
                        other => panic!("no such answer: {other:?}"),
                    });
                    assert_eq!(answer, old_answer(&state(), linked, lookup));
                    seen.insert(format!("{answer:?}"));
                }
            }
        }
    }
    // All five answers and both refusals were reached.
    assert_eq!(seen.len(), 7, "{seen:?}");
}

#[test]
fn a_row_of_another_store_gives_its_version_and_status() {
    let row = doc! {"document_schema_version": 1_i64, "status": "running"};
    let exact = StatusRow {
        version: Some(1),
        status: Some("running"),
    };
    assert_eq!(status_row(&row), exact);
    let absent = StatusRow {
        version: None,
        status: None,
    };
    assert_eq!(status_row(&doc! {}), absent);
    let other = doc! {"document_schema_version": 1_i32, "status": 1_i32};
    assert_eq!(status_row(&other), absent);
}

#[tokio::test]
async fn a_linked_proof_has_the_progress_of_its_operation() {
    let progress = |version, status| {
        let row = StatusRow { version, status };
        operation_progress::<Code>(Some(row), 1, OPERATION.into())
    };
    let live = || CreationOutcome::InProgress {
        operation_id: Some(OPERATION.into()),
    };
    for status in ["queued", "running", "ready", "waiting_for_connection"] {
        assert_eq!(progress(Some(1), Some(status)), Ok(live()));
        assert_eq!(progress(Some(2), Some(status)), Err(Unavailable));
        assert_eq!(progress(None, Some(status)), Err(Unavailable));
    }
    let recovery = CreationOutcome::Unknown(LegacyGap::RecoveryRequired);
    assert_eq!(progress(Some(1), Some("failed")), Ok(recovery));
    assert_eq!(progress(Some(2), Some("failed")), Err(Unavailable));
    for status in [None, Some("cancelled"), Some("")] {
        assert_eq!(progress(Some(1), status), Err(Unavailable));
    }

    let owner = owner();
    let request = request(&owner, LegacyOperation::AgentBootstrap);
    let row = || found([proof("agent_bootstrap", Some(OPERATION), pending())]);
    let operation = doc! {"_id": OPERATION, "status": "running", "document_schema_version": 1_i64};
    for (operations, expected) in [(vec![operation], Ok(live())), (vec![], Err(Unavailable))] {
        let answers = vec![("find", row()), ("find", found(operations))];
        let (answer, store) = looked_up(&request, asked(None, None), answers).await;
        assert_eq!(answer, expected);
        let read = &store.sent()[1];
        assert_eq!(read.get_str("find").unwrap(), "lifecycles");
        let filter = doc! {"_id": OPERATION, "owner": "owner"};
        assert_eq!(read.get_document("filter").unwrap(), &filter);
    }
}

#[tokio::test]
async fn a_direct_proof_is_in_progress_until_its_lease_ends() {
    let live = || CreationOutcome::InProgress { operation_id: None };
    let over = || CreationOutcome::Unknown(LegacyGap::RecoveryRequired);
    assert_eq!(direct_progress::<Code>(8, 7), live());
    assert_eq!(direct_progress::<Code>(7, 7), over());
    assert_eq!(direct_progress::<Code>(6, 7), over());

    let owner = owner();
    let request = request(&owner, LegacyOperation::Sandbox);
    let now = DateTime::now().timestamp_millis();
    for (until, expected) in [(now + 600_000, live()), (now - 1, over())] {
        let mut row = proof("sandbox", None, pending());
        row.insert("lease_until", DateTime::from_millis(until));
        let answers = vec![("find", found([row]))];
        let (answer, _) = looked_up(&request, asked(None, None), answers).await;
        assert_eq!(answer, Ok(expected));
    }
}

#[tokio::test]
async fn absence_needs_a_closed_day_and_no_later_deletion() {
    let none = AbsenceSeen::Asked {
        claim: None,
        operation: None,
    };
    assert_eq!(absence_gap(none), None);
    assert_eq!(absence_gap(AbsenceSeen::Day { closed: true }), None);
    assert_eq!(absence_gap(AbsenceSeen::OwnerDay { covered: true }), None);

    let owner = owner();
    let request = request(&owner, LegacyOperation::Sandbox);
    let coverage =
        |closed: i64| found([doc! {"_id": "coverage", "first_day": DAY - 3, "closed_day": closed}]);
    let deletion = doc! {"_id": "deletion", "document_schema_version": 1_i64, "status": "completed",
    "requested_at": "2030-01-01T00:00:00Z"};
    let uncovered = || Ok(CreationOutcome::Unknown(LegacyGap::CoverageUnavailable));
    let unnamed = || Ok(CreationOutcome::Unknown(LegacyGap::NoDurableEvidence));
    let empty = || ("find", found([]));
    for (asked, answers, expected) in [
        (asked(Some("claim"), None), vec![empty()], unnamed()),
        (asked(None, Some(OPERATION)), vec![empty()], unnamed()),
        (
            asked(None, None),
            vec![empty(), empty(), ("find", coverage(DAY - 1))],
            uncovered(),
        ),
        (
            asked(None, None),
            vec![
                empty(),
                empty(),
                ("find", coverage(DAY)),
                ("find", found([deletion])),
            ],
            uncovered(),
        ),
        (
            asked(None, None),
            vec![empty(), ("find", failure(1, false))],
            Err(Unavailable),
        ),
    ] {
        let reads = answers.len();
        let (answer, store) = looked_up(&request, asked, answers).await;
        assert_eq!(answer, expected);
        // The first open question ends the reads.
        assert_eq!(store.sent().len(), reads);
    }
}

#[test]
fn a_deletion_covers_only_later_days() {
    let unread = || -> Option<u64> { panic!("no time is read") };
    assert_eq!(owner_day(None, 1, DAY, unread), Ok(true));
    let row = |version, status| Some(StatusRow { version, status });
    let current = |status| row(Some(1), status);
    let completed = current(Some("completed"));
    let seconds = |day: u64| move || Some(day * 86_400 + 86_399);
    assert_eq!(owner_day(completed, 1, 7, seconds(6)), Ok(true));
    assert_eq!(owner_day(completed, 1, 7, seconds(7)), Ok(false));
    assert_eq!(owner_day(completed, 1, 7, || None), Err(Unavailable));
    let requested = current(Some("requested"));
    assert_eq!(owner_day(requested, 1, 7, unread), Ok(false));
    assert_eq!(owner_day(current(None), 1, 7, unread), Err(Unavailable));
    for version in [None, Some(0), Some(2)] {
        let old = row(version, Some("completed"));
        assert_eq!(owner_day(old, 1, 7, unread), Err(Unavailable));
    }
}

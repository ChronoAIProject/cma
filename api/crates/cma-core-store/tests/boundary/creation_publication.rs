use std::collections::VecDeque;
use std::sync::Mutex;

use cma_core_store::creation_publication::{
    claim_fence, claim_identity, evidence_unavailable, guarded_driver, lifecycle_write_error,
    link_operation, live_claim, operation_id_sha256, publish_sandbox, refuse_direct,
    refuse_validation,
    rules::{
        claim_proceeds, claim_split, claimed_fence, commits_outcome, confirmed_commit,
        publication_route, settlement_attempt, settlement_step, ClaimSeen, PublicationRoute,
        PublishedOrigin, SettlementEnd, SettlementStep,
    },
    transient_label, transition_claimed_outcome, write_claimed_outcome, LinkedCreation,
};
use cma_core_store::creation_startup::COLLECTION;
use cma_core_store::guarded::{FenceCheck, GuardedWriteError, TransitionOutcome};
use cma_core_store::transaction_terminal::publication::start_transaction;
use cma_kit_mongo::transactions::CommitResolution;
use layer2_core::profiles::content_digest;
use layer2_core::sandbox::store::{CreationFence, SandboxAdmission, SandboxAdmissionName};
use layer2_core::sandbox::{SandboxOrigin, SandboxSignInState, SandboxStatus};
use layer2_core::{StoreError, SubjectId};
use mongodb::{
    bson::{doc, Bson, DateTime, Document},
    error::Error,
    Collection, Database,
};

use super::scripted_server::{accepted, failure, found, matched, names, server, Commands};

const OPERATIONS: &str = "lifecycles";
const ID: &str = "operation-a";
const TOKEN: &str = "claim:pod:member:7";
const NOW: &str = "2026-01-01T00:00:00Z";
const UNAVAILABLE: &str = "Sandbox creation evidence store is unavailable";

/// Answers reads, writes and commits in this order. The barrier read and an abort are always accepted.
async fn store(answers: Vec<(&'static str, Document)>) -> (Database, Commands) {
    let answers = Mutex::new(VecDeque::from(answers));
    let (client, commands) = server(move |name, _| match name {
        "find" | "update" | "commitTransaction" => {
            let next = answers.lock().unwrap().pop_front();
            let (expected, answer) = next.expect("no command is expected here");
            assert_eq!(name, expected);
            answer
        }
        "aggregate" => found([]),
        _ => accepted(),
    })
    .await;
    (client.database("publication"), commands)
}

fn operations(database: &Database) -> Collection<Document> {
    database.collection(OPERATIONS)
}

fn owner() -> SubjectId {
    SubjectId("owner".into())
}

fn fence() -> CreationFence {
    CreationFence {
        record_id: "record".into(),
        generation: "generation".into(),
        epoch: "epoch".into(),
        lifecycle_lease: None,
    }
}

fn creation<'a>(
    database: &'a Database,
    owner: &'a SubjectId,
    fence: &'a CreationFence,
) -> LinkedCreation<'a> {
    LinkedCreation {
        database,
        operations: OPERATIONS,
        owner,
        fence,
        id: ID,
    }
}

/// The row of an operation that this token holds.
fn held(fence: i64) -> Document {
    doc! {"_id": ID, "status": "running", "op_lease": {"holder": "pod:member", "op_fence": fence}}
}

fn commit() -> (&'static str, Document) {
    ("commitTransaction", accepted())
}

/// The filter and the update of each write, with its collection.
fn writes(commands: &Commands) -> Vec<(String, Document, Document)> {
    let commands = commands.lock().unwrap();
    let writes = commands
        .iter()
        .filter(|command| command.contains_key("update"));
    writes
        .map(|command| {
            let write = command.get_array("updates").unwrap()[0]
                .as_document()
                .unwrap();
            let part = |name| write.get_document(name).unwrap().clone();
            let rows = command.get_str("update").unwrap().to_owned();
            (rows, part("q"), part("u"))
        })
        .collect()
}

fn pending() -> Document {
    doc! {"_id": "record", "document_schema_version": 1_i64, "owner": "owner",
    "generation": "generation", "epoch": "epoch", "state.kind": "pending"}
}

fn with(mut filter: Document, fields: Document) -> Document {
    filter.extend(fields);
    filter
}

/// A proof that no operation has and that has not ended.
fn direct() -> Document {
    with(
        pending(),
        doc! {"operation_id": {"$exists": false}, "$expr": {"$gt": ["$lease_until", "$$NOW"]}},
    )
}

fn linked() -> Document {
    with(
        pending(),
        doc! {"operation_id": ID, "operation": "agent_bootstrap"},
    )
}

fn refused(code: &str) -> Document {
    doc! {"$set": {"state": {"kind": "refused", "code": code}}}
}

fn unavailable<T: std::fmt::Debug>(result: Result<T, StoreError>) -> bool {
    matches!(result, Err(StoreError::Unavailable(text)) if text == UNAVAILABLE)
}

#[test]
fn a_claim_token_names_its_holder_and_a_positive_fence() {
    assert_eq!(claim_identity(TOKEN), Some(("pod:member", 7)));
    assert_eq!(claim_fence(TOKEN), Some(7));
    assert_eq!(claim_identity("claim:é:2"), Some(("é", 2)));
    assert_eq!(claim_identity("claim:a:+2"), Some(("a", 2)));
    let largest = "claim:a:9223372036854775807";
    assert_eq!(claim_fence(largest), Some(i64::MAX as u64));
    for malformed in [
        "",
        "claim",
        "claim:",
        "claim:7",
        "claim::7",
        "claim:a:",
        "claim:a:0",
        "claim:a:-1",
        "claim:a: 1",
        "claim:a:9223372036854775808",
        "Claim:a:7",
        "xclaim:a:7",
    ] {
        assert_eq!(claim_identity(malformed), None, "{malformed}");
        assert_eq!(claim_fence(malformed), None, "{malformed}");
    }
    assert_eq!(claim_split(b"claim:a:b:7"), Some(9));
    assert_eq!(claim_split(b"claim::7"), Some(6));
    assert_eq!(claim_split(b"claim:7"), None);
    assert_eq!(claimed_fence("a", Some(1)), Some(1));
    for (holder, fence) in [("", Some(1)), ("a", Some(0)), ("a", Some(-1)), ("a", None)] {
        assert_eq!(claimed_fence(holder, fence), None);
    }
}

#[test]
fn a_live_claim_is_matched_with_all_its_fields() {
    let expected = doc! {"_id": ID, "status": "running", "lease_token": TOKEN,
    "op_lease.holder": "pod:member", "op_lease.op_fence": 7_i64, "document_schema_version": 1_i64,
    "$expr": {"$and": [
        {"$in": [{"$type": "$op_lease.op_fence"}, ["int", "long"]]},
        {"$eq": [{"$type": "$lease_expires_at"}, "date"]},
        {"$gt": ["$lease_expires_at", "$$NOW"]},
    ]}};
    assert_eq!(live_claim(ID, TOKEN), expected);
    let nothing = doc! {"_id": ID, "$expr": false};
    assert_eq!(live_claim(ID, "claim:pod:0"), nothing);
}

#[tokio::test]
async fn a_denied_claim_writes_nothing() {
    use TransitionOutcome::{Applied, StaleFence, Superseded};
    let checked = |check| claim_proceeds(Some(7), ClaimSeen::Fence(check));
    assert_eq!(claim_proceeds(Some(7), ClaimSeen::Token), Ok(7));
    assert_eq!(claim_proceeds(None, ClaimSeen::Seal(1)), Err(Superseded));
    assert_eq!(checked(FenceCheck::Current), Ok(7));
    assert_eq!(checked(FenceCheck::StaleFence), Err(StaleFence));
    assert_eq!(checked(FenceCheck::Superseded), Err(Superseded));
    for (count, claim) in [(0, Err(Superseded)), (1, Ok(7)), (2, Err(Superseded))] {
        assert_eq!(claim_proceeds(Some(7), ClaimSeen::Seal(count)), claim);
    }

    let row = |fence| ("find", found([held(fence)]));
    let write = |count| ("update", matched(count));
    for (token, answers, outcome) in [
        ("claim:pod:0", vec![], Superseded),
        (TOKEN, vec![("find", found([]))], Superseded),
        (TOKEN, vec![row(8)], StaleFence),
        (TOKEN, vec![row(6)], StaleFence),
        (TOKEN, vec![row(7), write(0)], Superseded),
        (TOKEN, vec![row(7), write(1), write(1)], Applied),
    ] {
        let sent: Vec<_> = answers.iter().map(|(name, _)| *name).collect();
        let (database, commands) = store(answers).await;
        let mut session = database.client().start_session().await.unwrap();
        start_transaction(&mut session).await.unwrap();
        let rows = operations(&database);
        let predicate = doc! {"owner": "owner"};
        let update = doc! {"$set": {"phase": "x"}};
        let ended =
            transition_claimed_outcome(&rows, &mut session, ID, token, predicate, update.clone());
        assert_eq!(ended.await.unwrap(), outcome);
        assert_eq!(names(&commands), sent);
        let writes = writes(&commands);
        if let Some((rows, filter, sealed)) = writes.first() {
            let claim = doc! {"$and": [live_claim(ID, TOKEN), {"owner": "owner"}]};
            let expected = doc! {"$and": [claim, {"op_lease.op_fence": 7_i64}]};
            assert_eq!((rows.as_str(), filter), (OPERATIONS, &expected));
            assert_eq!(
                sealed,
                &doc! {"$inc": {"creation_publication_fence": 1_i64}}
            );
        }
        assert!(writes.iter().skip(1).all(|(_, _, sent)| *sent == update));
    }
}

#[tokio::test]
async fn a_claimed_outcome_is_stored_only_by_a_confirmed_commit() {
    use TransitionOutcome::{Applied, StaleFence, Superseded};
    assert!(commits_outcome(Applied));
    assert!(!commits_outcome(StaleFence) && !commits_outcome(Superseded));
    assert_eq!(confirmed_commit::<u8>(CommitResolution::Committed), Ok(()));
    for lost in [
        CommitResolution::Retry(5),
        CommitResolution::Unknown(5),
        CommitResolution::Failed(5),
    ] {
        assert_eq!(confirmed_commit(lost), Err(5));
    }

    let applied = || {
        vec![
            ("find", found([held(7)])),
            ("update", matched(1)),
            ("update", matched(1)),
        ]
    };
    let write = async |answers| {
        let (database, commands) = store(answers).await;
        let update = doc! {"$set": {"phase": "x"}};
        let rows = operations(&database);
        let ended = write_claimed_outcome(&rows, database.client(), ID, TOKEN, update).await;
        (ended, names(&commands).pop().unwrap())
    };
    let mut stored = applied();
    stored.push(commit());
    let (ended, last) = write(stored).await;
    assert!(matches!(ended, Ok(true)) && last == "commitTransaction");
    let (ended, last) = write(vec![("find", found([held(8)]))]).await;
    assert!(matches!(ended, Ok(false)) && last == "abortTransaction");
    let (ended, last) = write(vec![("find", failure(1, false))]).await;
    assert!(unavailable(ended) && last == "abortTransaction");
    let mut lost = applied();
    lost.push(("commitTransaction", failure(1, false)));
    assert!(unavailable(write(lost).await.0));
}

#[tokio::test]
async fn a_direct_proof_settles_only_while_it_is_live() {
    let bootstrap = with(direct(), doc! {"operation": "agent_bootstrap"});
    for count in [0, 1] {
        let answers = vec![("update", matched(count)); 3];
        let (database, commands) = store(answers).await;
        let proofs = database.collection(COLLECTION);
        let mut session = database.client().start_session().await.unwrap();
        start_transaction(&mut session).await.unwrap();
        let settled = count == 1;
        let ended = link_operation(&database, "owner", &fence(), ID, &mut session).await;
        assert_eq!(ended.unwrap(), settled);
        let ended = refuse_validation(&proofs, &owner(), &fence(), "code", &mut session).await;
        assert_eq!(ended.unwrap(), settled);
        let ended = refuse_direct(&database, &owner(), &fence(), "limit").await;
        assert_eq!(ended.unwrap(), settled);

        let writes = writes(&commands);
        let link = doc! {"$set": {"operation_id": ID}};
        let sent = writes
            .iter()
            .map(|(_, filter, update)| (filter.clone(), update.clone()));
        assert_eq!(
            sent.collect::<Vec<_>>(),
            [
                (bootstrap.clone(), link),
                (bootstrap.clone(), refused("code")),
                (direct(), refused("limit")),
            ]
        );
        assert!(writes.iter().all(|(rows, _, _)| rows == COLLECTION));
        let commands = commands.lock().unwrap();
        let updates = commands
            .iter()
            .filter(|command| command.contains_key("update"));
        let in_transaction: Vec<_> = updates.map(|sent| sent.contains_key("txnNumber")).collect();
        assert!(in_transaction[0] && in_transaction[1]);
    }
}

fn admission(origin: SandboxOrigin, fence: Option<CreationFence>) -> SandboxAdmission {
    let mut sandbox = super::legacy_receipts::sandbox("sbx_a");
    sandbox.origin = origin;
    sandbox.status = SandboxStatus::Provisioning;
    sandbox.retired_at = None;
    sandbox.profile.digest = content_digest(&sandbox.profile.content).unwrap();
    sandbox.credential.key_generation = 0;
    sandbox.credential.delivered = false;
    sandbox.credential.sign_in = SandboxSignInState::Required;
    let name = SandboxAdmissionName::Exact(sandbox.name.clone());
    let mut admission = SandboxAdmission::new(sandbox, name, 3, NOW.into()).unwrap();
    admission.creation_fence = fence;
    admission
}

#[tokio::test]
async fn a_sandbox_is_published_on_the_path_of_its_origin() {
    use PublishedOrigin::{Lifecycle, Manual, Other};
    let lease = Some((ID, TOKEN));
    for (origin, lease, route) in [
        (Manual, None, PublicationRoute::Direct(5)),
        (Manual, lease, PublicationRoute::Refused),
        (Lifecycle(ID), None, PublicationRoute::Refused),
        (Lifecycle("other"), lease, PublicationRoute::Refused),
        (Other, None, PublicationRoute::Refused),
        (Other, lease, PublicationRoute::Refused),
        (
            Lifecycle(ID),
            lease,
            PublicationRoute::Linked {
                fence: 5,
                id: ID,
                token: TOKEN,
            },
        ),
    ] {
        assert_eq!(publication_route(Some(5), origin, lease), route);
        let nothing = publication_route(None::<u8>, origin, lease);
        assert_eq!(nothing, PublicationRoute::Nothing);
    }

    let lifecycle = |id: &str| SandboxOrigin::Lifecycle {
        operation_id: id.into(),
    };
    let trigger = SandboxOrigin::Trigger {
        launch_id: "launch".into(),
    };
    let leased = || {
        Some(CreationFence {
            lifecycle_lease: Some((ID.into(), TOKEN.into())),
            ..fence()
        })
    };
    let write = |count| ("update", matched(count));
    let row = |fence| ("find", found([held(fence)]));
    let manual = with(direct(), doc! {"operation": "sandbox"});
    for (origin, fence, answers, published, proof) in [
        (SandboxOrigin::Manual, None, vec![], true, None),
        (trigger, Some(fence()), vec![], false, None),
        (SandboxOrigin::Manual, leased(), vec![], false, None),
        (lifecycle("other"), leased(), vec![], false, None),
        (lifecycle(ID), leased(), vec![row(8)], false, None),
        (lifecycle(ID), leased(), vec![row(7), write(0)], false, None),
        (
            SandboxOrigin::Manual,
            Some(fence()),
            vec![write(0)],
            false,
            Some(manual.clone()),
        ),
        (
            SandboxOrigin::Manual,
            Some(fence()),
            vec![write(1)],
            true,
            Some(manual),
        ),
        (
            lifecycle(ID),
            leased(),
            vec![row(7), write(1), write(1)],
            true,
            Some(linked()),
        ),
    ] {
        let sent: Vec<_> = answers.iter().map(|(name, _)| *name).collect();
        let (database, commands) = store(answers).await;
        let mut session = database.client().start_session().await.unwrap();
        start_transaction(&mut session).await.unwrap();
        let admission = admission(origin, fence);
        let ended = publish_sandbox(&database, OPERATIONS, &admission, "sbx_a", &mut session).await;
        assert_eq!(ended.unwrap(), published);
        assert_eq!(names(&commands), sent);
        let mut writes = writes(&commands);
        if let Some(proof) = proof {
            let (_, filter, update) = writes.pop().unwrap();
            let created = doc! {"$set": {"state": {"kind": "created", "sandbox_id": "sbx_a"}}};
            assert_eq!((filter, update), (proof, created));
        }
        if let Some((rows, filter, _)) = writes.pop() {
            let claim = with(live_claim(ID, TOKEN), doc! {"owner": "owner"});
            let expected = doc! {"$and": [claim, {"op_lease.op_fence": 7_i64}]};
            assert_eq!((rows.as_str(), filter), (OPERATIONS, expected));
        }
    }
}

/// The part of the filter that every settlement adds to find an operation without a result.
fn unpublished(filter: Document) -> Document {
    with(
        filter,
        doc! {"sandbox_id": Bson::Null, "agent_id": Bson::Null,
        "creation_fence.record_id": "record", "creation_fence.generation": "generation",
        "creation_fence.epoch": "epoch"},
    )
}

#[tokio::test]
async fn a_settlement_writes_the_operation_and_its_proof() {
    let (owner, fence) = (owner(), fence());
    let write = |count| ("update", matched(count));
    let failed = doc! {"$set": {"status": "failed"}};

    // The holder of the claim seals the operation, writes it, and then writes the proof.
    let answers = vec![
        ("find", found([held(7)])),
        write(1),
        write(1),
        write(1),
        commit(),
    ];
    let (database, commands) = store(answers).await;
    let ended = creation(&database, &owner, &fence).refuse(TOKEN, failed.clone(), "code");
    assert!(matches!(ended.await, Ok(true)));
    let live = with(live_claim(ID, TOKEN), doc! {"owner": "owner"});
    let claim = doc! {"$and": [live_claim(ID, TOKEN), unpublished(live)]};
    let sent = writes(&commands);
    let sealed = doc! {"$and": [claim, {"op_lease.op_fence": 7_i64}]};
    assert_eq!((sent[0].0.as_str(), &sent[0].1), (OPERATIONS, &sealed));
    assert_eq!((sent[1].0.as_str(), &sent[1].2), (OPERATIONS, &failed));
    assert_eq!((&sent[2].1, &sent[2].2), (&linked(), &refused("code")));

    // Without a claim the operation keeps the values that were read.
    let row = doc! {"_id": ID, "status": "queued"};
    let read = || ("find", found([row.clone()]));
    let known = doc! {"_id": ID, "owner": "owner", "document_schema_version": 1_i64};
    let waiting = doc! {"status": {"$in": ["queued", "running", "waiting_for_connection"]}};
    let ended =
        doc! {"status": "failed", "lease_token": Bson::Null, "lease_expires_at": Bson::Null};
    let fenced = doc! {"$inc": {"creation_publication_fence": 1_i64}};
    let cancelled = (unpublished(with(known.clone(), waiting)), failed.clone());
    let recovered = (unpublished(with(known, ended)), fenced);
    for (cancel, (filter, update)) in [(true, cancelled), (false, recovered)] {
        for (operation, proof, settled) in
            [(0, None, false), (1, Some(0), false), (1, Some(1), true)]
        {
            let mut answers = vec![read(), write(operation)];
            answers.extend(proof.map(write));
            answers.extend(settled.then(commit));
            let (database, commands) = store(answers).await;
            let creation = creation(&database, &owner, &fence);
            let ended = if cancel {
                creation.cancel(failed.clone(), "code").await
            } else {
                creation.recover_failed("code").await
            };
            assert!(matches!(ended, Ok(done) if done == settled));
            let sent = writes(&commands);
            let captured = doc! {"status": "queued", "op_lease": Bson::Null,
            "lease_token": Bson::Null, "lease_expires_at": Bson::Null};
            let expected = doc! {"$and": [filter.clone(), captured]};
            assert_eq!(sent[0], (OPERATIONS.into(), expected, update.clone()));
            assert_eq!(sent.len(), 1 + usize::from(proof.is_some()));
            if let Some(proof) = sent.get(1) {
                assert_eq!((&proof.1, &proof.2), (&linked(), &refused("code")));
            }
            let last = names(&commands).pop().unwrap();
            let end = if settled {
                "commitTransaction"
            } else {
                "abortTransaction"
            };
            assert_eq!(last, end);
        }
    }

    // One read outside a transaction tells whether the refusal is stored.
    for rows in [vec![], vec![doc! {"_id": "record"}]] {
        let stored = !rows.is_empty();
        let (database, commands) = store(vec![("find", found(rows))]).await;
        let ended = creation(&database, &owner, &fence).is_refused("code").await;
        assert!(matches!(ended, Ok(refused) if refused == stored));
        let commands = commands.lock().unwrap();
        let find = commands.iter().find(|sent| sent.contains_key("find"));
        let find = find.unwrap();
        let expected = with(
            linked(),
            doc! {"state.kind": "refused", "state.code": "code"},
        );
        assert_eq!(find.get_document("filter").unwrap(), &expected);
        assert_eq!(find.get_document("projection").unwrap(), &doc! {"_id": 1});
        assert!(!find.contains_key("txnNumber"));
    }
}

#[tokio::test]
async fn a_lost_settlement_is_repeated_four_times() {
    for attempt in 0..4 {
        assert!(settlement_attempt(attempt));
    }
    assert!(!settlement_attempt(4) && !settlement_attempt(u32::MAX));

    let (owner, fence) = (owner(), fence());
    let settle = async |answers| {
        let (database, commands) = store(answers).await;
        let creation = creation(&database, &owner, &fence);
        let ended = creation.recover_failed("code").await;
        (ended, names(&commands))
    };
    let lost = ("find", failure(112, true));
    let (ended, sent) = settle(vec![lost.clone(); 4]).await;
    let text = "Sandbox creation refusal retry budget exhausted";
    assert!(matches!(ended, Err(StoreError::Unavailable(found)) if found == text));
    assert_eq!(sent, ["find", "abortTransaction"].repeat(4));

    let (ended, sent) = settle(vec![lost, ("find", found([]))]).await;
    assert!(matches!(ended, Ok(false)));
    assert_eq!(sent, ["find", "abortTransaction"].repeat(2));

    let (ended, sent) = settle(vec![("find", failure(1, false))]).await;
    assert!(unavailable(ended));
    assert_eq!(sent, ["find", "abortTransaction"]);

    // A row without a readable status is reported with the original text.
    let row = doc! {"_id": ID, "lease_expires_at": DateTime::from_millis(0)};
    let (ended, sent) = settle(vec![("find", found([row]))]).await;
    let text = "invalid lifecycle status";
    assert!(matches!(ended, Err(StoreError::Malformed(found)) if found == text));
    assert_eq!(sent, ["find", "abortTransaction"]);
}

#[test]
fn every_end_of_a_settlement_has_its_own_step() {
    type End = SettlementEnd<&'static str, u8>;
    let failed = |transient| End::Failed {
        transient,
        error: "write",
    };
    for (end, step) in [
        (End::NotSettled, SettlementStep::NotSettled),
        (failed(Some(true)), SettlementStep::Again),
        (failed(Some(false)), SettlementStep::Refused("write")),
        (failed(None), SettlementStep::Refused("write")),
        (
            End::Sent(CommitResolution::Committed),
            SettlementStep::Settled,
        ),
        (End::Sent(CommitResolution::Retry(5)), SettlementStep::Again),
        (
            End::Sent(CommitResolution::Unknown(5)),
            SettlementStep::Unacknowledged(5),
        ),
        (
            End::Sent(CommitResolution::Failed(5)),
            SettlementStep::Unavailable(5),
        ),
    ] {
        assert_eq!(settlement_step(end), step);
    }
}

#[tokio::test]
async fn errors_keep_their_kind_and_text() {
    let text = || GuardedWriteError::Invalid("text".into());
    let driver = || GuardedWriteError::Mongo(Error::custom("driver"));
    assert!(matches!(lifecycle_write_error(text()), StoreError::Malformed(kept) if kept == "text"));
    for error in [
        lifecycle_write_error(driver()),
        evidence_unavailable(Error::custom("driver")),
    ] {
        assert!(matches!(error, StoreError::Unavailable(kept) if kept == UNAVAILABLE));
    }
    let kept = guarded_driver(text());
    assert_eq!(kept.get_custom::<String>().unwrap(), "text");
    let kept = guarded_driver(driver());
    assert_eq!(kept.get_custom::<&str>().unwrap(), &"driver");

    assert_eq!(transient_label(&text()), None);
    assert_eq!(transient_label(&driver()), Some(false));
    let (database, _) = store(vec![("find", failure(112, true))]).await;
    let lost = operations(&database).find_one(doc! {}).await.unwrap_err();
    assert_eq!(transient_label(&GuardedWriteError::Mongo(lost)), Some(true));

    // The digest of the published SHA-256 example.
    let digest = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    assert_eq!(operation_id_sha256("abc"), digest);
}

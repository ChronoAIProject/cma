//! The recovery carrier is read, inserted and replaced only in the transaction of the caller.
use super::mongo_peer::{found, Peer};
use super::recovery_carrier_fixture::{agent, stored};
use cma_core_store::{
    agent_capacity_recovery::{
        records::{collection, encode, insert, read, replace, StoredRecovery},
        COLLECTION,
    },
    agent_log_segments::{transaction_scope::TransactionScope, TransactionLogError},
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{doc, Document};

/// The work after one more step of the same request.
fn successor(current: &StoredRecovery) -> StoredRecovery {
    let mut next = current.clone();
    next.work.revision += 1;
    next.result.agent_revision += 1;
    next.result.through_seq += 1;
    next
}

fn conflict(answer: Result<(), TransactionLogError>) -> bool {
    matches!(
        answer,
        Err(TransactionLogError::Domain(SandboxStoreError::Conflict))
    )
}

#[tokio::test]
async fn a_carrier_is_read_and_written_in_the_scope() {
    let original = stored();
    let (row, key) = (
        encode(&original).unwrap(),
        original.work.request.key().unwrap(),
    );
    let answer = row.clone();
    let wanted = key.clone();
    let peer = Peer::start(move |command| {
        let filter = command.get_document("filter").ok()?;
        let known = filter.get_str("_id").unwrap() == wanted;
        found(command, known.then(|| answer.clone()).into_iter().collect())
    })
    .await;
    let store = peer.store();
    assert_eq!(collection(&store).name(), COLLECTION);
    let mut session = peer.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    peer.sent();

    let found = read(&store, &key, &agent(), &mut scope).await.unwrap();
    assert_eq!(found, Some(original.clone()));
    assert_eq!(
        read(&store, "other", &agent(), &mut scope).await.unwrap(),
        None
    );
    insert(&store, &original, &mut scope).await.unwrap();
    let next = successor(&original);
    replace(&store, &original, &next, &mut scope).await.unwrap();

    let sent = peer.sent();
    for (command, name) in sent.iter().zip(["find", "find", "insert", "update"]) {
        assert_eq!(command.get_str(name).unwrap(), COLLECTION);
        assert_eq!(command.get("txnNumber"), sent[0].get("txnNumber"));
        assert_eq!(command.get("lsid"), sent[0].get("lsid"));
        assert!(!command.get_bool("autocommit").unwrap());
    }
    assert_eq!(sent.len(), 4);
    let first = |command: &Document, field| {
        let rows = command.get_array(field).unwrap();
        assert_eq!(rows.len(), 1);
        rows[0].as_document().unwrap().clone()
    };
    assert_eq!(first(&sent[2], "documents"), row);
    let update = first(&sent[3], "updates");
    let next = encode(&next).unwrap();
    // The whole prior carrier is the filter, and only the work and its result change.
    assert_eq!(update.get_document("q").unwrap(), &row);
    assert_eq!(
        update.get_document("u").unwrap(),
        &doc! {"$set": {"work": next.get("work"), "result": next.get("result")}}
    );
}

#[tokio::test]
async fn an_occupied_key_is_a_conflict_and_any_other_error_stays() {
    for (code, occupied) in [(11_000, true), (121, false)] {
        let peer = Peer::start(move |command| {
            command.contains_key("insert").then(|| {
                doc! {"ok": 1, "n": 0, "writeErrors": [
                    {"index": 0, "code": code, "errmsg": "insert refused"},
                ]}
            })
        })
        .await;
        let mut session = peer.client.start_session().await.unwrap();
        let mut scope = TransactionScope::start(&mut session).await.unwrap();
        match insert(&peer.store(), &stored(), &mut scope).await {
            Err(TransactionLogError::Driver(error)) if !occupied => {
                assert!(error.to_string().contains("insert refused"), "{error}");
            }
            answer => assert!(occupied && conflict(answer), "code {code}"),
        }
    }
}

#[tokio::test]
async fn a_replacement_keeps_the_original_work() {
    let peer = Peer::start(|_| None).await;
    let store = peer.store();
    let mut session = peer.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    peer.sent();
    let original = stored();
    let changes: [fn(&mut StoredRecovery); 7] = [
        // A changed request is a conflict, although its times no longer fit each other either.
        |next| next.work.request.requested_at = "2026-11-12T00:00:00Z".into(),
        |next| next.work.target.home_identity = "other-home".into(),
        |next| next.work.revision -= 1,
        |next| next.work.revision += 1,
        |next| next.result.agent_revision -= 1,
        |next| next.result.through_seq -= 2,
        // The three numbers move on together. Another number in the place of the work revision is refused.
        |next| next.work.revision = next.result.agent_revision,
    ];
    for (at, change) in changes.into_iter().enumerate() {
        let mut next = successor(&original);
        change(&mut next);
        let answer = replace(&store, &original, &next, &mut scope).await;
        assert!(conflict(answer), "change {at}");
    }
    assert!(
        peer.sent().is_empty(),
        "a refused replacement writes nothing"
    );

    // The log may stay where it was.
    let mut same_log = successor(&original);
    same_log.result.through_seq -= 1;
    replace(&store, &original, &same_log, &mut scope)
        .await
        .unwrap();
    assert_eq!(peer.sent().len(), 1);

    // A carrier that changed in the meantime matches no row.
    let peer = Peer::start(|command| {
        command
            .contains_key("update")
            .then(|| doc! {"ok": 1, "n": 0_i32, "nModified": 0_i32})
    })
    .await;
    let mut session = peer.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let next = successor(&original);
    let answer = replace(&peer.store(), &original, &next, &mut scope).await;
    assert!(conflict(answer));
}

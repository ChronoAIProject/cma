//! The operation that answers a repeated create request.
use super::{
    lifecycle_claims::{claimed, row, Operation},
    mongo_peer::{found, Peer},
};
use cma_core_store::agent_lifecycle_operations::{
    winner::{lookup_ingress, read_winner, IngressRequest, StoredOperations},
    OperationError,
};
use layer2_core::{operation_keys::DeterministicKeyTree, StoreError};
use mongodb::bson::{doc, Bson, Document, Timestamp};

const OPERATIONS: &str = "operations";

async fn holding(operation: Option<&Operation>) -> Peer {
    let rows: Vec<Document> = operation
        .map(|operation| {
            let mut row = row(operation);
            row.extend(doc! {"owner": "owner", "key": "key"});
            row
        })
        .into_iter()
        .collect();
    Peer::start(move |command| found(command, rows.clone())).await
}

macro_rules! stored {
    ($peer:expr) => {
        StoredOperations::<Operation> {
            operations: &$peer.client.database("peer_fixture").collection(OPERATIONS),
            fields: Operation::fields,
            request_digest: Operation::request_digest,
        }
    };
}

fn asking<D: FnOnce() -> Result<String, StoreError>>(digest: D) -> IngressRequest<'static, D> {
    IngressRequest {
        owner: "owner",
        key: "key",
        digest,
    }
}

fn unasked() -> Result<String, StoreError> {
    panic!("the digest of the request is not needed")
}

fn refusal<T: std::fmt::Debug>(result: Result<T, OperationError>) -> StoreError {
    match result {
        Err(OperationError::Refused(error)) => error,
        other => panic!("no refusal: {other:?}"),
    }
}

#[tokio::test]
async fn a_scope_is_found_by_its_digest_or_its_old_key() {
    let peer = holding(None).await;
    let found = lookup_ingress(&stored!(peer), asking(unasked), None).await;
    assert_eq!(found.unwrap(), None);
    let sent = peer.sent();
    assert_eq!(sent.len(), 1);
    let scope = DeterministicKeyTree::ingress_scope_key("owner", "create_agent_lifecycle", "key");
    assert_eq!(
        sent[0].get_document("filter").unwrap(),
        &doc! {"owner": "owner", "$or": [
            {"ingress_scope": scope}, {"ingress_scope": {"$exists": false}, "key": "key"},
        ]}
    );
    assert!(!sent[0].contains_key("maxTimeMS"));
}

#[tokio::test]
async fn another_version_is_refused() {
    for version in [0, 2] {
        let mut operation = claimed(3);
        operation.document_schema_version = version;
        let peer = holding(Some(&operation)).await;
        let found = lookup_ingress(&stored!(peer), asking(unasked), None).await;
        assert_eq!(
            refusal(found),
            StoreError::Malformed(format!("unsupported document schema version {version}"))
        );
    }
}

#[tokio::test]
async fn only_the_same_request_is_answered() {
    let mut saved = claimed(3);
    saved.payload_sha256 = Some("saved digest".into());
    let computed = claimed(3);
    for (operation, digest, same) in [
        (&saved, "saved digest", true),
        (&saved, "digest of request", false),
        (&computed, "digest of request", true),
        (&computed, "saved digest", false),
    ] {
        let peer = holding(Some(operation)).await;
        let request = asking(|| Ok(digest.to_owned()));
        let found = lookup_ingress(&stored!(peer), request, None).await;
        if same {
            assert_eq!(found.unwrap().as_ref(), Some(operation));
        } else {
            let conflict = StoreError::RevisionConflict {
                expected: 0,
                actual: 1,
            };
            assert_eq!(refusal(found), conflict);
        }
    }
    let peer = holding(Some(&saved)).await;
    let unreadable = || Err(StoreError::Malformed("no digest".into()));
    let found = lookup_ingress(&stored!(peer), asking(unreadable), None).await;
    assert_eq!(refusal(found), StoreError::Malformed("no digest".into()));
}

#[tokio::test]
async fn a_winner_is_read_at_the_time_of_its_loser() {
    let winner = claimed(3);
    let digest = || Ok("digest of request".to_owned());
    let met_at = Timestamp {
        time: 70,
        increment: 3,
    };
    for met_at in [Some(met_at), None] {
        let peer = holding(Some(&winner)).await;
        let read = read_winner(&stored!(peer), asking(digest), met_at).await;
        assert_eq!(read.unwrap(), winner);
        let sent = peer.sent();
        assert_eq!(sent.len(), 1);
        let concern = sent[0].get_document("readConcern").ok();
        let after = concern.and_then(|concern| concern.get_timestamp("afterClusterTime").ok());
        assert_eq!(after, met_at);
        let limit = match sent[0].get("maxTimeMS") {
            Some(Bson::Int32(limit)) => i64::from(*limit),
            Some(Bson::Int64(limit)) => *limit,
            other => panic!("no time limit: {other:?}"),
        };
        assert_eq!(limit, 5000);
    }
    let peer = holding(None).await;
    let read = read_winner(&stored!(peer), asking(digest), Some(met_at)).await;
    assert_eq!(
        refusal(read),
        StoreError::Unavailable("lifecycle operation is not majority visible".into())
    );
}

#[tokio::test]
async fn a_returned_winner_must_belong_to_its_owner_and_scope() {
    let operation = claimed(3);
    let scope = DeterministicKeyTree::ingress_scope_key("owner", "create_agent_lifecycle", "key");
    let cases = [
        (
            doc! {"owner": "owner", "key": "other", "ingress_scope": &scope},
            true,
        ),
        (doc! {"owner": "owner", "key": "key"}, true),
        (
            doc! {"owner": "other", "key": "key", "ingress_scope": &scope},
            false,
        ),
        (
            doc! {"owner": "owner", "key": "key", "ingress_scope": "other"},
            false,
        ),
        (
            doc! {"owner": "owner", "key": "key", "ingress_scope": Bson::Null},
            false,
        ),
        (
            doc! {"owner": "owner", "key": "key", "ingress_scope": 42},
            false,
        ),
        (doc! {"owner": "owner", "key": "other"}, false),
    ];
    for (metadata, accepted) in cases {
        let mut stored = row(&operation);
        stored.extend(metadata);
        let peer = Peer::start(move |command| found(command, vec![stored.clone()])).await;
        let answer = lookup_ingress(
            &stored!(peer),
            asking(|| {
                assert!(
                    accepted,
                    "refused scope must not compute the request digest"
                );
                Ok("digest of request".to_owned())
            }),
            None,
        )
        .await;
        if accepted {
            assert_eq!(answer.unwrap(), Some(operation.clone()));
        } else {
            assert_eq!(
                refusal(answer),
                StoreError::Malformed("lifecycle winner outside its ingress scope".into())
            );
        }
        assert_eq!(peer.sent().len(), 1);
    }
}

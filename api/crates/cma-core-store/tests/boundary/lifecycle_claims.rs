//! Claims and takeovers of the stored Agent operations.
use super::mongo_peer::{found, Peer};
use cma_core_store::agent_lifecycle_operations::{
    claims::*, writes::LifecycleEvent, OperationError, OperationFields,
};
use layer2_core::StoreError;
use mongodb::{
    bson::{doc, Bson, Document},
    Database,
};
use serde::{Deserialize, Serialize};

const OPERATIONS: &str = "operations";
const MEMBERS: &str = "members";
const HOLDER: &str = "old:member";

/// The fields that the custody and the replay of an operation read.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub(super) struct Operation {
    #[serde(rename = "_id")]
    pub id: String,
    pub status: String,
    pub shard_id: Option<u16>,
    pub op_lease: Option<Document>,
    pub lease_token: Option<String>,
    pub payload_sha256: Option<String>,
    pub request: String,
    pub events: Vec<LifecycleEvent>,
    pub document_schema_version: i64,
}

impl Operation {
    pub(super) fn fields(&self) -> OperationFields<'_> {
        OperationFields {
            id: &self.id,
            schema_version: self.document_schema_version,
            shard_id: self.shard_id,
            status: &self.status,
            claim: self.op_lease.as_ref(),
            lease_token: self.lease_token.as_deref(),
            events: &self.events,
            saved_digest: self.payload_sha256.as_deref(),
        }
    }

    pub(super) fn request_digest(&self) -> Result<String, StoreError> {
        Ok(format!("digest of {}", self.request))
    }
}

/// An operation in the shard 7 that the old member holds with this fence.
pub(super) fn claimed(fence: i64) -> Operation {
    Operation {
        id: "operation".into(),
        status: "running".into(),
        shard_id: Some(7),
        op_lease: Some(doc! {"holder": HOLDER, "op_fence": fence}),
        lease_token: Some(format!("claim:{HOLDER}:{fence}")),
        payload_sha256: None,
        request: "request".into(),
        events: Vec::new(),
        document_schema_version: 1,
    }
}

pub(super) fn row(operation: &Operation) -> Document {
    mongodb::bson::serialize_to_document(operation).unwrap()
}

fn ended() -> Document {
    doc! {"terminated_by_incarnation": {"$type": "string"}}
}

fn refused<T: std::fmt::Debug>(result: Result<T, OperationError>) {
    let expected = StoreError::Malformed("invalid member-owned lifecycle claim".into());
    assert!(matches!(result, Err(OperationError::Refused(error)) if error == expected));
}

/// What the database answers: the named holders, the ended members, the found operations and the claimed one.
#[derive(Clone, Default)]
struct Stage {
    holders: Vec<Bson>,
    members: Vec<Document>,
    found: Vec<Document>,
    claimed: Option<Document>,
}

impl Stage {
    async fn peer(self) -> Peer {
        Peer::start(move |command| {
            let name = command.keys().next()?.as_str();
            match (name, command.get_str(name).unwrap_or_default()) {
                ("distinct", OPERATIONS) => Some(doc! {"ok": 1, "values": self.holders.clone()}),
                ("find", MEMBERS) => found(command, self.members.clone()),
                ("find", OPERATIONS) => found(command, self.found.clone()),
                ("findAndModify", OPERATIONS) => {
                    Some(doc! {"ok": 1, "value": self.claimed.clone()})
                }
                _ => None,
            }
        })
        .await
    }
}

fn database(peer: &Peer) -> Database {
    peer.client.database("peer_fixture")
}

macro_rules! claims {
    ($peer:expr) => {
        OperationClaims::<Operation> {
            operations: &database(&$peer).collection(OPERATIONS),
            fields: Operation::fields,
            members: database(&$peer).collection(MEMBERS),
            ended: ended(),
        }
    };
}

#[test]
fn a_takeover_names_its_exact_claim() {
    let named = takeover(claimed(3).fields()).unwrap();
    assert_eq!(
        (named.id.as_str(), named.holder.as_str(), named.shard_id),
        ("operation", HOLDER, Some(7))
    );
    let changed = |change: fn(&mut Operation)| {
        let mut operation = claimed(3);
        change(&mut operation);
        takeover(operation.fields()).map_err(OperationError::from)
    };
    refused(changed(|operation| operation.op_lease = None));
    refused(changed(|operation| {
        operation.op_lease = Some(doc! {"op_fence": 3_i64});
    }));
    refused(changed(|operation| {
        operation.op_lease = Some(doc! {"holder": 7, "op_fence": 3_i64});
    }));
    refused(changed(|operation| {
        operation.op_lease = Some(doc! {"holder": HOLDER, "op_fence": 3_i32});
    }));
    refused(changed(|operation| operation.lease_token = None));
    refused(changed(|operation| {
        operation.lease_token = Some(format!("claim:{HOLDER}:4"));
    }));
    refused(takeover(claimed(0).fields()).map_err(OperationError::from));
    refused(takeover(claimed(-1).fields()).map_err(OperationError::from));
}

#[test]
fn a_token_holds_only_its_stored_claim() {
    let operation = claimed(3);
    let token = format!("claim:{HOLDER}:3");
    assert!(holds_claim(operation.fields(), &token, Some((HOLDER, 3))));
    for (token, named) in [
        (token.as_str(), None),
        (token.as_str(), Some(("other", 3))),
        (token.as_str(), Some((HOLDER, 4))),
        ("claim:old:member:4", Some((HOLDER, 3))),
    ] {
        assert!(
            !holds_claim(operation.fields(), token, named),
            "{token} {named:?}"
        );
    }
    let mut free = operation.clone();
    free.op_lease = None;
    assert!(!holds_claim(free.fields(), &token, Some((HOLDER, 3))));
    free = operation;
    free.lease_token = None;
    assert!(!holds_claim(free.fields(), &token, Some((HOLDER, 3))));
}

#[test]
fn a_snapshot_matches_the_unchanged_claim() {
    let mut operation = claimed(3);
    assert_eq!(
        claim_snapshot(operation.fields()),
        doc! {
            "status": "running", "op_lease": {"holder": HOLDER, "op_fence": 3_i64},
            "lease_token": "claim:old:member:3",
        }
    );
    operation.op_lease = None;
    operation.lease_token = None;
    assert_eq!(
        claim_snapshot(operation.fields()),
        doc! {"status": "running", "op_lease": Bson::Null, "lease_token": Bson::Null}
    );
}

#[tokio::test]
async fn a_seal_needs_the_live_claim_of_its_owner() {
    for (matched, expected) in [(1_i32, true), (0, false), (2, false)] {
        let peer = Peer::start(move |_| Some(doc! {"ok": 1, "n": matched, "nModified": 0})).await;
        let operations = database(&peer).collection(OPERATIONS);
        let mut session = peer.client.start_session().await.unwrap();
        let live = doc! {"_id": "operation", "lease_token": "token"};
        let sealed = seal_claim(&operations, live, "owner", &mut session).await;
        assert_eq!(sealed.unwrap(), expected);
        let sent = peer.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(
            sent[0].get_array("updates").unwrap(),
            &vec![Bson::Document(doc! {
                "q": {"_id": "operation", "lease_token": "token", "owner": "owner"},
                "u": {"$inc": {"creation_publication_fence": 1_i64}},
            })]
        );
    }
}

/// The filter of a claim that counts from the stored fence.
fn imported(scope: Document) -> Document {
    let mut filter = scope;
    filter.extend(doc! {
        "_id": "operation", "document_schema_version": 1_i64,
        "op_lease.op_fence": {"$not": {"$gte": i64::MAX}},
    });
    filter
}

#[tokio::test]
async fn each_scan_claims_its_own_operations() {
    let due = |path: &str| {
        doc! {"$or": [
            {"$in": [{"$type": path}, ["missing", "null"]]},
            {"$and": [{"$eq": [{"$type": path}, "date"]}, {"$lte": [path, "$$NOW"]}]},
        ]}
    };
    let work = doc! {"$or": [
        {"status": "queued", "$expr": due("$retry_at")},
        {"status": {"$in": ["running", "ready"]}, "$expr": due("$lease_expires_at")},
    ]};
    let connection = doc! {"status": "waiting_for_connection", "$expr": due("$retry_at")};
    for (connection_wait, scope) in [(false, work), (true, connection)] {
        let stage = Stage {
            claimed: Some(row(&claimed(4))),
            ..Stage::default()
        };
        let peer = stage.peer().await;
        let answer = claims!(peer)
            .claim_for_member("operation", "member", connection_wait)
            .await;
        assert_eq!(answer.unwrap(), Some(claimed(4)));
        let sent = peer.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].get_document("query").unwrap(), &imported(scope));
        assert!(sent[0].get_bool("new").unwrap());
    }
    let free = Stage::default().peer().await;
    let answer = claims!(free)
        .claim_for_member("operation", "member", false)
        .await;
    assert_eq!(answer.unwrap(), None);
}

#[tokio::test]
async fn a_claim_needs_a_named_member() {
    let stage = Stage {
        members: vec![doc! {"_id": HOLDER}],
        ..Stage::default()
    };
    let peer = stage.peer().await;
    let claims = claims!(peer);
    refused(claims.claim_for_member("operation", "", false).await);
    refused(
        claims
            .take_over(&takeover(claimed(3).fields()).unwrap(), "")
            .await,
    );
    let written = |command: &Document| command.contains_key("findAndModify");
    assert!(!peer.sent().iter().any(written));
}

const LIVE: &str = "live-member";

fn asked<'a>(live_members: &'a [String], buckets: &'a [u16]) -> LostClaims<'a> {
    LostClaims {
        live_members,
        buckets,
        include_unsharded: true,
    }
}

/// A claimed operation whose claim belongs to its member.
fn bound(fence: i64) -> Operation {
    let mut operation = claimed(fence);
    let claim = operation.op_lease.as_mut().unwrap();
    claim.insert("member_bound", true);
    operation
}

#[tokio::test]
async fn only_the_claims_of_ended_members_are_found() {
    let mut malformed = bound(3);
    malformed.lease_token = None;
    let stage = Stage {
        holders: vec![HOLDER.into(), "second".into()],
        members: vec![doc! {"_id": HOLDER}, doc! {"_id": 7}],
        found: vec![row(&malformed), row(&bound(3))],
        claimed: None,
    };
    let peer = stage.peer().await;
    let live = [LIVE.to_owned()];
    let lost = claims!(peer)
        .discover_lost_claims(asked(&live, &[7, 9]))
        .await;
    let lost = lost.unwrap();
    let ids: Vec<_> = lost.iter().map(|claim| claim.holder.as_str()).collect();
    assert_eq!(ids, [HOLDER]);

    let sent = peer.sent();
    let lost = |holder: Document| {
        doc! {
            "document_schema_version": 1_i64, "status": {"$in": ["running", "ready"]},
            "op_lease.member_bound": true, "op_lease.holder": holder,
            "$or": [{"shard_id": {"$in": [7_i32, 9_i32]}}, {"$and": [
                {"shard_id": Bson::Null}, {"$expr": {"$literal": true}},
            ]}],
        }
    };
    assert_eq!(sent.len(), 3);
    assert_eq!(sent[0].get_str("key").unwrap(), "op_lease.holder");
    assert_eq!(
        sent[0].get_document("query").unwrap(),
        &lost(doc! {"$type": "string", "$nin": [LIVE]})
    );
    assert_eq!(
        sent[1].get_document("filter").unwrap(),
        &doc! {
            "terminated_by_incarnation": {"$type": "string"},
            "_id": {"$in": [HOLDER, "second"]},
        }
    );
    let concern = sent[1].get_document("readConcern").unwrap();
    assert_eq!(concern.get_str("level").unwrap(), "majority");
    assert_eq!(
        sent[2].get_document("filter").unwrap(),
        &lost(doc! {"$in": [HOLDER]})
    );
    assert_eq!(
        sent[2].get_document("sort").unwrap(),
        &doc! {"created_at": 1, "_id": 1}
    );
    assert_eq!(sent[2].get_i64("limit").unwrap(), 16);
}

/// A changed stored row, the worker that reads it, and whether its claim is lost.
type FoundCase = (fn(&mut Operation), LostClaims<'static>, bool);

#[tokio::test]
async fn a_found_claim_is_judged_again() {
    let live: &'static [String] = vec![HOLDER.to_owned()].leak();
    let plain = asked(&[], &[7]);
    let sharded = LostClaims {
        include_unsharded: false,
        ..plain
    };
    let cases: [FoundCase; 11] = [
        (|_| (), plain, true),
        (|row| row.status = "ready".into(), plain, true),
        (|row| row.shard_id = None, plain, true),
        (|row| row.shard_id = None, sharded, false),
        (|row| row.shard_id = Some(8), plain, false),
        (|row| row.status = "queued".into(), plain, false),
        (|row| row.document_schema_version = 2, plain, false),
        (|row| row.op_lease = claimed(3).op_lease, plain, false),
        (
            |row| {
                let claim = row.op_lease.as_mut().unwrap();
                claim.insert("member_bound", "true");
            },
            plain,
            false,
        ),
        (|row| row.op_lease = None, plain, false),
        (|_| (), asked(live, &[7]), false),
    ];
    for (number, (change, asked, lost)) in cases.into_iter().enumerate() {
        let mut stored = bound(3);
        change(&mut stored);
        let stage = Stage {
            holders: vec![HOLDER.into()],
            members: vec![doc! {"_id": HOLDER}],
            found: vec![row(&stored)],
            claimed: None,
        };
        let peer = stage.peer().await;
        let found = claims!(peer).discover_lost_claims(asked).await.unwrap();
        assert_eq!(found.len(), usize::from(lost), "case {number}");
    }
}

#[tokio::test]
async fn only_running_or_ready_work_is_taken_over() {
    for (status, asked) in [("running", 2), ("ready", 2), ("queued", 0), ("failed", 0)] {
        let mut stored = claimed(3);
        stored.status = status.into();
        let stage = Stage {
            members: vec![doc! {"_id": HOLDER}],
            ..Stage::default()
        };
        let peer = stage.peer().await;
        let previous = takeover(stored.fields()).unwrap();
        let answer = claims!(peer).take_over(&previous, "successor").await;
        if asked == 0 {
            refused(answer);
        } else {
            assert_eq!(answer.unwrap(), None);
        }
        assert_eq!(peer.sent().len(), asked, "{status}");
    }
}

#[tokio::test]
async fn a_search_without_a_holder_ends() {
    let holders: Vec<Bson> = vec![HOLDER.into()];
    for (holders, members, reads) in [
        (vec![], vec![], 1),
        (holders.clone(), vec![], 2),
        (holders, vec![doc! {"_id": 7}], 2),
    ] {
        let stage = Stage {
            holders,
            members,
            found: vec![row(&bound(3))],
            claimed: None,
        };
        let peer = stage.peer().await;
        let lost = claims!(peer).discover_lost_claims(asked(&[], &[7])).await;
        assert!(lost.unwrap().is_empty());
        assert_eq!(peer.sent().len(), reads);
    }
}

#[tokio::test]
async fn a_member_takes_nothing_over_from_itself() {
    let peer = Stage::default().peer().await;
    let claims = claims!(peer);
    refused(
        claims
            .take_over(&takeover(claimed(3).fields()).unwrap(), HOLDER)
            .await,
    );
    let last = takeover(claimed(i64::MAX).fields()).unwrap();
    refused(claims.take_over(&last, "successor").await);
    assert!(peer.sent().is_empty());
}

#[tokio::test]
async fn a_takeover_replaces_only_the_claim_that_was_read() {
    let previous = takeover(claimed(3).fields()).unwrap();
    // The end of the former member is not confirmed.
    let stage = Stage {
        claimed: Some(row(&claimed(4))),
        ..Stage::default()
    };
    let peer = stage.clone().peer().await;
    let answer = claims!(peer).take_over(&previous, "successor").await;
    assert_eq!(answer.unwrap(), None);
    let sent = peer.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].get_document("filter").unwrap(),
        &doc! {"terminated_by_incarnation": {"$type": "string"}, "_id": HOLDER}
    );
    let concern = sent[0].get_document("readConcern").unwrap();
    assert_eq!(concern.get_str("level").unwrap(), "majority");

    // It is confirmed, and the claim was still stored or has changed meanwhile.
    for written in [Some(claimed(4)), None] {
        let stage = Stage {
            members: vec![doc! {"_id": HOLDER}],
            claimed: written.as_ref().map(row),
            ..Stage::default()
        };
        let peer = stage.peer().await;
        let answer = claims!(peer).take_over(&previous, "successor").await;
        assert_eq!(answer.unwrap(), written);
        let sent = peer.sent();
        assert_eq!(sent.len(), 2);
        assert_eq!(
            sent[1].get_document("query").unwrap(),
            &doc! {
                "status": "running", "shard_id": 7_i32, "op_lease.member_bound": true,
                "op_lease.holder": HOLDER, "op_lease.op_fence": 3_i64,
                "lease_token": "claim:old:member:3", "_id": "operation",
                "document_schema_version": 1_i64,
            }
        );
    }
}

#[tokio::test]
async fn a_claim_counts_attempts_and_fence() {
    let update = |member: &str, prior: Bson| {
        vec![
            Bson::Document(doc! {"$set": {
                "attempts": {"$add": [{"$ifNull": ["$attempts", 0_i64]}, 1_i64]},
                "op_lease": {
                    "holder": {"$literal": member},
                    "member_bound": true,
                    "op_fence": {"$add": [prior, 1_i64]},
                },
            }}),
            Bson::Document(doc! {"$set": {
                "status": "running",
                "updated_at": "$$NOW",
                "lease_expires_at": {"$add": ["$$NOW", 5000_i64]},
                "lease_token": {"$concat": [
                    "claim:", {"$literal": member}, ":", {"$toString": "$op_lease.op_fence"}
                ]},
                "connection": Bson::Null,
                "retry_at": Bson::Null,
            }}),
        ]
    };
    let stage = Stage {
        members: vec![doc! {"_id": HOLDER}],
        ..Stage::default()
    };
    let peer = stage.peer().await;
    let claims = claims!(peer);
    let claim = claims.claim_for_member("operation", "member", false);
    assert_eq!(claim.await.unwrap(), None);
    let previous = takeover(claimed(3).fields()).unwrap();
    assert_eq!(claims.take_over(&previous, "next").await.unwrap(), None);
    let sent = peer.sent();
    let stored = doc! {"$max": [
        {"$ifNull": ["$op_lease.op_fence", 0_i64]}, {"$ifNull": ["$attempts", 0_i64]}
    ]};
    assert_eq!(
        sent[0].get_array("update").unwrap(),
        &update("member", Bson::Document(stored))
    );
    assert_eq!(
        sent[2].get_array("update").unwrap(),
        &update("next", Bson::Int64(3))
    );
}

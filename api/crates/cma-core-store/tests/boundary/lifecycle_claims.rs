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

/// The stored type of this field, as the server compares it.
fn typed(path: &str, value: impl Into<Bson>) -> Document {
    let value: Bson = value.into();
    doc! {"$eq": [{"$type": path}, {"$type": {"$literal": value}}]}
}

#[test]
fn a_snapshot_matches_the_unchanged_claim() {
    let mut operation = claimed(3);
    assert_eq!(
        claim_snapshot(operation.fields()),
        doc! {
            "status": "running", "op_lease": {"holder": HOLDER, "op_fence": 3_i64},
            "lease_token": "claim:old:member:3",
            "$expr": {"$and": [
                typed("$status", "running"),
                {"$eq": ["$status", {"$literal": "running"}]},
                typed("$op_lease", doc! {"holder": HOLDER, "op_fence": 3_i64}),
                typed("$op_lease.holder", HOLDER),
                typed("$op_lease.op_fence", 3_i64),
                {"$eq": ["$op_lease", {"$literal": {"holder": HOLDER, "op_fence": 3_i64}}]},
                typed("$lease_token", "claim:old:member:3"),
                {"$eq": ["$lease_token", {"$literal": "claim:old:member:3"}]},
            ]},
        }
    );
    operation.op_lease = None;
    operation.lease_token = None;
    assert_eq!(
        claim_snapshot(operation.fields()),
        doc! {
            "status": "running", "op_lease": Bson::Null, "lease_token": Bson::Null,
            "$expr": {"$and": [
                typed("$status", "running"),
                {"$eq": ["$status", {"$literal": "running"}]},
                {"$in": [{"$type": "$op_lease"}, ["missing", "null"]]},
                {"$in": [{"$type": "$lease_token"}, ["missing", "null"]]},
            ]},
        }
    );
}

#[tokio::test]
async fn a_seal_needs_the_live_claim_of_its_owner() {
    for (matched, expected) in [(1_i32, true), (0, false), (2, false)] {
        let peer = Peer::start(move |_| Some(doc! {"ok": 1, "n": matched, "nModified": 0})).await;
        let operations = database(&peer).collection(OPERATIONS);
        let mut session = peer.client.start_session().await.unwrap();
        let condition = doc! {"$gt": ["$lease_expires_at", "$$NOW"]};
        let live = doc! {
            "_id": "operation", "lease_token": "token", "$expr": condition.clone(),
        };
        let sealed = seal_claim(&operations, live, "owner", &mut session).await;
        assert_eq!(sealed.unwrap(), expected);
        let sent = peer.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(
            sent[0].get_array("updates").unwrap(),
            &vec![Bson::Document(doc! {
                "q": {
                    "_id": "operation", "lease_token": "token", "owner": "owner",
                    "$expr": {"$and": [condition, {"$eq": ["$owner", {"$literal": "owner"}]}]},
                },
                "u": {"$inc": {"creation_publication_fence": 1_i64}},
            })]
        );
    }
}

/// The filter of a claim that counts from the stored fence.
fn imported(scope: Document) -> Document {
    let mut filter = scope;
    filter.extend(doc! {
        "_id": "operation",
        "document_schema_version": {
            "$eq": 1_i64, "$type": ["int", "long"], "$not": {"$type": "array"},
        },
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
    let term = |names: &[&str], path: &str| {
        doc! {
            "status": {"$in": names},
            "$expr": {"$and": [{"$in": ["$status", names]}, due(path)]},
        }
    };
    let work = doc! {"$or": [
        term(&["queued"], "$retry_at"),
        term(&["running", "ready"], "$lease_expires_at"),
    ]};
    let connection = term(&["waiting_for_connection"], "$retry_at");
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
    let live: &'static [String] = vec![LIVE.to_owned(), HOLDER.to_owned()].leak();
    let others: &'static [String] = vec![LIVE.to_owned(), "second".to_owned()].leak();
    let plain = asked(&[], &[7]);
    let sharded = LostClaims {
        include_unsharded: false,
        ..plain
    };
    let cases: [FoundCase; 14] = [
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
        (|_| (), asked(others, &[4, 7]), true),
        (|_| (), asked(others, &[]), false),
        (
            |row| {
                let claim = row.op_lease.as_mut().unwrap();
                claim.insert("holder", Bson::Null);
            },
            plain,
            false,
        ),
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
                "lease_token": "claim:old:member:3",
                "$expr": {"$and": [
                    typed("$status", "running"),
                    {"$eq": ["$status", {"$literal": "running"}]},
                    {"$in": [{"$type": "$shard_id"}, ["int", "long"]]},
                    {"$eq": ["$shard_id", {"$literal": 7_i32}]},
                    typed("$op_lease.member_bound", true),
                    {"$eq": ["$op_lease.member_bound", {"$literal": true}]},
                    typed("$op_lease.holder", HOLDER),
                    {"$eq": ["$op_lease.holder", {"$literal": HOLDER}]},
                    typed("$op_lease.op_fence", 3_i64),
                    {"$eq": ["$op_lease.op_fence", {"$literal": 3_i64}]},
                    typed("$lease_token", "claim:old:member:3"),
                    {"$eq": ["$lease_token", {"$literal": "claim:old:member:3"}]},
                ]},
                "_id": "operation",
                "document_schema_version": {
                    "$eq": 1_i64, "$type": ["int", "long"], "$not": {"$type": "array"},
                },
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

/// A list that holds the value is not the value, and a number of another type is not the number.
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable replica set"]
async fn a_claim_inside_a_list_is_never_replaced() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB replica set");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let name = format!("lifecycle_claims_{}", uuid::Uuid::new_v4().simple());
    let db = client.database(&name);
    let rows = db.collection::<Document>(OPERATIONS);
    let members = db.collection::<Document>(MEMBERS);
    members
        .insert_one(doc! {"_id": HOLDER, "terminated_by_incarnation": "next"})
        .await
        .unwrap();
    let claims = OperationClaims::<Operation> {
        operations: &db.collection(OPERATIONS),
        fields: Operation::fields,
        members,
        ended: ended(),
    };
    let store = async |row: &Document| {
        rows.replace_one(doc! {"_id": "operation"}, row.clone())
            .upsert(true)
            .await
            .unwrap();
    };
    let listed = |row: &Document, field: &str| {
        let mut changed = row.clone();
        let value = Bson::Array(vec![row.get(field).unwrap().clone()]);
        changed.insert(field, value);
        changed
    };

    // The server compares 1.0 and 1 as equal numbers.
    let versioned = |row: &Document| {
        let mut changed = row.clone();
        changed.insert("document_schema_version", 1.0);
        changed
    };

    // An ordinary claim of queued work, and of work whose lease was never set.
    let mut queued = claimed(3);
    queued.op_lease = None;
    queued.lease_token = None;
    for status in ["queued", "running", "ready"] {
        queued.status = status.into();
        let exact = row(&queued);
        let fields = ["status", "document_schema_version"];
        let mut changes = fields.map(|field| listed(&exact, field)).to_vec();
        changes.push(versioned(&exact));
        for changed in changes {
            store(&changed).await;
            let claim = claims.claim_for_member("operation", "next", false).await;
            assert_eq!(claim.unwrap(), None, "{status} {changed}");
            assert_eq!(rows.find_one(doc! {}).await.unwrap(), Some(changed));
        }
        store(&exact).await;
        let claim = claims.claim_for_member("operation", "next", false).await;
        let claim = claim.unwrap().unwrap();
        assert_eq!(claim.status, "running");
        assert_eq!(claim.lease_token.as_deref(), Some("claim:next:1"));
    }

    // A takeover of the exact claim that was read.
    let previous = takeover(bound(3).fields()).unwrap();
    let exact = row(&bound(3));
    let fields = [
        "status",
        "shard_id",
        "op_lease",
        "lease_token",
        "document_schema_version",
    ];
    let mut changes: Vec<_> = fields.iter().map(|field| listed(&exact, field)).collect();
    for field in ["member_bound", "holder", "op_fence"] {
        let mut changed = exact.clone();
        changed.insert(
            "op_lease",
            listed(exact.get_document("op_lease").unwrap(), field),
        );
        changes.push(changed);
    }
    let fenced = |fence: Bson| {
        let mut changed = exact.clone();
        let claim = changed.get_document_mut("op_lease").unwrap();
        claim.insert("op_fence", fence);
        changed
    };
    let numbers = [fenced(Bson::Int32(3)), fenced(Bson::Double(3.0))];
    changes.extend(numbers.clone());
    let mut halved = exact.clone();
    halved.insert("shard_id", 7.0);
    changes.push(halved);
    changes.push(versioned(&exact));
    for changed in changes {
        store(&changed).await;
        let claim = claims.take_over(&previous, "next").await;
        assert_eq!(claim.unwrap(), None, "{changed}");
        assert_eq!(rows.find_one(doc! {}).await.unwrap(), Some(changed));
    }
    store(&exact).await;
    let claim = claims.take_over(&previous, "next").await.unwrap().unwrap();
    assert_eq!(claim.lease_token.as_deref(), Some("claim:next:4"));

    // The snapshot of a held and of a free operation. A free one may store null or nothing.
    let matched = async |operation: &Operation, row: &Document| {
        store(row).await;
        let filter = claim_snapshot(operation.fields());
        rows.count_documents(filter).await.unwrap() == 1
    };
    let held = bound(3);
    assert!(matched(&held, &exact).await);
    for field in ["status", "op_lease", "lease_token"] {
        assert!(!matched(&held, &listed(&exact, field)).await, "{field}");
    }
    for changed in &numbers {
        assert!(!matched(&held, changed).await, "{changed}");
    }
    queued.status = "queued".into();
    let empty = row(&queued);
    assert!(matched(&queued, &empty).await);
    for field in ["op_lease", "lease_token"] {
        let mut missing = empty.clone();
        missing.remove(field);
        assert!(matched(&queued, &missing).await, "{field}");
        assert!(!matched(&queued, &listed(&empty, field)).await, "{field}");
        assert!(
            !matched(&queued, &{
                let mut changed = empty.clone();
                changed.insert(field, exact.get(field).unwrap().clone());
                changed
            })
            .await,
            "{field}"
        );
    }

    // A seal needs its owner as the stored text, not as a member of a list.
    let mut session = client.start_session().await.unwrap();
    for (stored, sealed) in [
        (Bson::from("owner"), true),
        (Bson::Array(vec!["owner".into()]), false),
        ("other".into(), false),
    ] {
        let mut owned = exact.clone();
        owned.insert("owner", stored);
        store(&owned).await;
        let claim = claim_snapshot(held.fields());
        let answer = seal_claim(&rows, claim, "owner", &mut session).await;
        assert_eq!(answer.unwrap(), sealed);
        let row = rows.find_one(doc! {}).await.unwrap().unwrap();
        assert_eq!(row.contains_key("creation_publication_fence"), sealed);
    }
    db.drop().await.unwrap();
}

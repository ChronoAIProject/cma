//! Writes of a worker under the claim of its Agent operation.
use super::lifecycle_claims::{claimed, row, Operation};
use super::mongo_peer::{found, Peer};
use cma_core_store::agent_lifecycle_operations::{claims::LEASE, writes::*, OperationError};
use layer2_core::{operation_keys::sandbox_shard_id, StoreError};
use mongodb::bson::{deserialize_from_bson, doc, Bson, DateTime, Document};
use std::time::Duration;

const OPERATIONS: &str = "operations";

fn live() -> Document {
    doc! {"_id": "operation", "lease_token": "claim:old:member:3"}
}

/// The filter of the live claim with more conditions.
fn live_and(more: Document) -> Document {
    let mut filter = live();
    filter.extend(more);
    filter
}

/// A database whose updates match this number of rows and whose reads give this row.
async fn peer(matched: i32, stored: Option<Document>) -> Peer {
    Peer::start(move |command| {
        let name = command.keys().next()?.as_str();
        match name {
            "update" => Some(doc! {"ok": 1, "n": matched, "nModified": matched}),
            "find" => found(command, stored.iter().cloned().collect()),
            "findAndModify" => Some(doc! {"ok": 1, "value": stored.clone()}),
            _ => None,
        }
    })
    .await
}

macro_rules! claimed {
    ($peer:expr) => {
        ClaimedOperation::<Operation> {
            operations: &$peer.client.database("peer_fixture").collection(OPERATIONS),
            fields: Operation::fields,
            live: live(),
        }
    };
}

/// The filter and the change of the only update.
fn update(peer: &Peer) -> (Document, Bson) {
    let mut sent = peer.sent();
    sent.retain(|command| command.contains_key("update"));
    assert_eq!(sent.len(), 1);
    let updates = sent[0].get_array("updates").unwrap();
    assert_eq!(updates.len(), 1);
    let update = updates[0].as_document().unwrap();
    assert_eq!(update.len(), 2);
    let filter = update.get_document("q").unwrap().clone();
    (filter, update.get("u").unwrap().clone())
}

/// The fields that a plain update sets, without the time of the change.
fn plain(change: &Bson) -> Document {
    let mut set = change
        .as_document()
        .unwrap()
        .get_document("$set")
        .unwrap()
        .clone();
    assert!(matches!(set.remove("updated_at"), Some(Bson::DateTime(_))));
    set
}

/// The fields that an update by the server sets, without the time of the change.
fn computed(change: &Bson) -> Document {
    let stages = change.as_array().unwrap();
    assert_eq!(stages.len(), 1);
    let stage = stages[0].as_document().unwrap();
    assert_eq!(stage.len(), 1);
    let mut set = stage.get_document("$set").unwrap().clone();
    assert_eq!(set.remove("updated_at"), Some(Bson::String("$$NOW".into())));
    set
}

fn queued(delay: i64) -> Document {
    doc! {
        "status": "queued", "retry_at": {"$add": ["$$NOW", delay]},
        "lease_token": Bson::Null, "lease_expires_at": Bson::Null,
        "op_lease.holder": Bson::Null, "op_lease.member_bound": Bson::Null,
    }
}

fn lost<T: std::fmt::Debug>(result: Result<T, OperationError>) {
    let expected = StoreError::RevisionConflict {
        expected: 0,
        actual: 1,
    };
    assert!(matches!(result, Err(OperationError::Refused(error)) if error == expected));
}

fn malformed<T: std::fmt::Debug>(result: Result<T, OperationError>, text: &str) {
    let expected = StoreError::Malformed(text.into());
    assert!(matches!(result, Err(OperationError::Refused(error)) if error == expected));
}

fn event(sequence: u64, phase: &str, status: &str) -> LifecycleEvent {
    LifecycleEvent {
        sequence,
        phase: phase.into(),
        status: status.into(),
        message: format!("{phase} {status}"),
        occurred_at: "earlier".into(),
    }
}

fn with_events(events: &[LifecycleEvent]) -> Document {
    let mut operation = claimed(3);
    operation.events = events.to_vec();
    row(&operation)
}

/// The number, phase, status and message of each event that the update appends.
fn appended(change: &Bson) -> Vec<(u64, String, String, String)> {
    let change = change.as_document().unwrap();
    let push = change.get_document("$push").unwrap();
    let push = push.get_document("events").unwrap();
    assert_eq!(push.get_i32("$slice").unwrap(), -32);
    let events = push.get("$each").unwrap().clone();
    let events: Vec<LifecycleEvent> = deserialize_from_bson(events).unwrap();
    events
        .into_iter()
        .map(|event| {
            assert_ne!(event.occurred_at, "earlier");
            assert!(!event.occurred_at.is_empty());
            (event.sequence, event.phase, event.status, event.message)
        })
        .collect()
}

fn numbered(sequence: u64, phase: &str, status: &str) -> (u64, String, String, String) {
    (
        sequence,
        phase.into(),
        status.into(),
        format!("new {phase} {status}"),
    )
}

#[tokio::test]
async fn a_lost_claim_writes_nothing() {
    let found = peer(1, None).await;
    claimed!(found).mark_agent("agent").await.unwrap();
    let (filter, change) = update(&found);
    assert_eq!(filter, live());
    assert_eq!(plain(&change), doc! {"agent_id": "agent"});

    for matched in [0, 2] {
        let peer = peer(matched, None).await;
        lost(claimed!(peer).mark_agent("agent").await);
        lost(claimed!(peer).renew().await);
        lost(claimed!(peer).retry(1).await);
        lost(claimed!(peer).retry_sandbox_quota(None).await);
        lost(claimed!(peer).mark_sandbox("sandbox").await);
        lost(claimed!(peer).pin_repository_commit("commit").await);
        lost(claimed!(peer).pin_public_repository("url", "commit").await);
        let access = AccessPin {
            owner: "owner",
            commit: "commit",
            value: Bson::Null,
        };
        lost(claimed!(peer).pin_repository_access(access).await);
        lost(claimed!(peer).wait_for_connection(Bson::Null).await);
    }
    let gone = peer(1, None).await;
    lost(claimed!(gone).parent_ready_budget().await);
    lost(
        claimed!(gone)
            .record_progress(&[("sandbox", "running", "")])
            .await,
    );
    let sent = gone.sent();
    let first = |command: &Document| command.keys().next().unwrap().clone();
    assert!(sent.iter().all(|command| first(command) != "update"));
    let changed = peer(0, Some(with_events(&[]))).await;
    lost(
        claimed!(changed)
            .record_progress(&[("sandbox", "running", "")])
            .await,
    );
}

#[tokio::test]
async fn a_retry_waits_longer_each_time() {
    for (attempts, delay) in [
        (0, 5_000),
        (1, 5_000),
        (2, 10_000),
        (3, 20_000),
        (4, 40_000),
        (5, 60_000),
        (u32::MAX, 60_000),
    ] {
        let peer = peer(1, None).await;
        claimed!(peer).retry(attempts).await.unwrap();
        let (filter, change) = update(&peer);
        assert_eq!(filter, live());
        assert_eq!(computed(&change), queued(delay), "{attempts}");
    }
}

#[tokio::test]
async fn a_quota_refusal_is_retried_twice() {
    for (refusals, stored, delay, next) in [
        (None, Bson::Null, 5_000, 1_i64),
        (Some(1), Bson::Int64(1), 10_000, 2),
    ] {
        let peer = peer(1, None).await;
        assert!(claimed!(peer).retry_sandbox_quota(refusals).await.unwrap());
        let (filter, change) = update(&peer);
        let free = doc! {
            "sandbox_id": Bson::Null, "agent_id": Bson::Null, "sandbox_quota_refusals": stored,
        };
        assert_eq!(filter, live_and(free));
        let mut expected = queued(delay);
        expected.insert("sandbox_quota_refusals", next);
        assert_eq!(computed(&change), expected);
    }
    for refusals in [0, 2, 3, u32::MAX] {
        let peer = peer(1, None).await;
        let retried = claimed!(peer).retry_sandbox_quota(Some(refusals)).await;
        assert!(!retried.unwrap());
        assert!(peer.sent().is_empty());
    }
}

#[tokio::test]
async fn the_ready_budget_only_shrinks() {
    for (deadline, now, left) in [
        (700_000, 100_000, 600_000),
        (700_001, 100_000, 600_000),
        (700_000, 100_001, 599_999),
        (100_001, 100_000, 1),
        (100_000, 100_000, 0),
        (100_000, 700_000, 0),
        (i64::MAX, i64::MIN, 600_000),
        (i64::MIN, i64::MAX, 0),
    ] {
        let stored = doc! {
            "parent_ready_deadline_at": DateTime::from_millis(deadline),
            "authority_now": DateTime::from_millis(now),
        };
        let peer = peer(1, Some(stored)).await;
        let budget = claimed!(peer).parent_ready_budget().await.unwrap();
        assert_eq!(budget, Duration::from_millis(left), "{deadline} {now}");
        let sent = peer.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].get_document("query").unwrap(), &live());
        assert!(sent[0].get_bool("new").unwrap());
        assert_eq!(
            sent[0].get_document("fields").unwrap(),
            &doc! {"_id": 0, "parent_ready_deadline_at": 1, "authority_now": "$$NOW"}
        );
        let first = doc! {"$cond": [
            {"$eq": [{"$type": "$parent_ready_deadline_at"}, "missing"]},
            {"$add": ["$$NOW", 600_000_i64]},
            "$parent_ready_deadline_at",
        ]};
        assert_eq!(
            sent[0].get_array("update").unwrap(),
            &vec![Bson::Document(
                doc! {"$set": {"parent_ready_deadline_at": first}}
            )]
        );
    }
}

#[tokio::test]
async fn an_unreadable_deadline_is_refused() {
    let time = DateTime::from_millis(100_000);
    for stored in [
        doc! {"authority_now": time},
        doc! {"parent_ready_deadline_at": time},
        doc! {"parent_ready_deadline_at": 100_000_i64, "authority_now": time},
        doc! {"parent_ready_deadline_at": time, "authority_now": "now"},
        doc! {"parent_ready_deadline_at": Bson::Null, "authority_now": time},
    ] {
        let peer = peer(1, Some(stored)).await;
        let budget = claimed!(peer).parent_ready_budget().await;
        malformed(budget, "invalid parent readiness deadline");
    }
}

#[tokio::test]
async fn one_write_takes_two_observations_at_most() {
    let observed = [
        ("sandbox", "running", "new sandbox running"),
        ("sandbox", "ready", "new sandbox ready"),
        ("agent", "running", "new agent running"),
    ];
    for count in [0, 3] {
        let peer = peer(1, Some(with_events(&[]))).await;
        malformed(
            claimed!(peer).record_progress(&observed[..count]).await,
            "lifecycle progress requires one or two adjacent observations",
        );
        assert!(peer.sent().is_empty());
    }
    for count in [1, 2] {
        let peer = peer(1, Some(with_events(&[]))).await;
        let recorded = claimed!(peer).record_progress(&observed[..count]).await;
        recorded.unwrap();
        let (_, change) = update(&peer);
        let expected = [
            numbered(1, "sandbox", "running"),
            numbered(2, "sandbox", "ready"),
        ];
        assert_eq!(appended(&change), expected[..count]);
    }
}

#[tokio::test]
async fn each_transition_is_recorded_once() {
    let stored = [
        event(1, "sandbox", "running"),
        event(2, "sandbox", "ready"),
        event(3, "agent", "running"),
    ];
    // The same transition again, and any later one of a phase that was ready.
    for observed in [
        &[("agent", "running", "")][..],
        &[("sandbox", "running", ""), ("sandbox", "late", "")],
        &[("sandbox", "ready", ""), ("agent", "running", "")],
    ] {
        let peer = peer(1, Some(with_events(&stored))).await;
        let recorded = claimed!(peer).record_progress(observed).await;
        recorded.unwrap();
        let sent = peer.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].get_document("filter").unwrap(), &live());
    }
    // Two observations of one write are compared with each other too.
    for (observed, expected) in [
        (
            [
                ("agent", "late", "new agent late"),
                ("agent", "late", "again"),
            ],
            numbered(4, "agent", "late"),
        ),
        (
            [
                ("agent", "ready", "new agent ready"),
                ("agent", "late", "again"),
            ],
            numbered(4, "agent", "ready"),
        ),
        (
            [
                ("agent", "running", "again"),
                ("agent", "ready", "new agent ready"),
            ],
            numbered(4, "agent", "ready"),
        ),
    ] {
        let peer = peer(1, Some(with_events(&stored))).await;
        claimed!(peer).record_progress(&observed).await.unwrap();
        let (_, change) = update(&peer);
        assert_eq!(appended(&change), [expected]);
    }
}

#[tokio::test]
async fn new_events_follow_the_highest_number() {
    let stored = [
        event(3, "source", "ready"),
        event(7, "sandbox", "running"),
        event(5, "profile", "ready"),
    ];
    let peer = peer(1, Some(with_events(&stored))).await;
    let observed = [
        ("sandbox", "ready", "new sandbox ready"),
        ("agent", "running", "new agent running"),
    ];
    claimed!(peer).record_progress(&observed).await.unwrap();
    let (filter, change) = update(&peer);
    let events = with_events(&stored).get("events").unwrap().clone();
    assert_eq!(filter, live_and(doc! {"events": events}));
    assert_eq!(plain(&change), doc! {"phase": "agent"});
    assert_eq!(
        appended(&change),
        [
            numbered(8, "sandbox", "ready"),
            numbered(9, "agent", "running")
        ]
    );
}

#[tokio::test]
async fn the_numbers_end_with_the_signed_range() {
    let last = i64::MAX as u64;
    let observed = [
        ("sandbox", "ready", "new sandbox ready"),
        ("agent", "running", "new agent running"),
    ];
    let stored = with_events(&[event(last - 1, "sandbox", "running")]);
    let one = peer(1, Some(stored.clone())).await;
    claimed!(one).record_progress(&observed[..1]).await.unwrap();
    let (_, change) = update(&one);
    assert_eq!(appended(&change), [numbered(last, "sandbox", "ready")]);

    let two = peer(1, Some(stored)).await;
    malformed(
        claimed!(two).record_progress(&observed).await,
        "lifecycle event sequence exhausted",
    );
    let sent = two.sent();
    assert!(sent.iter().all(|command| !command.contains_key("update")));
}

#[tokio::test]
async fn a_sandbox_is_bound_once() {
    let peer = peer(1, None).await;
    claimed!(peer).mark_sandbox("sandbox").await.unwrap();
    let (filter, change) = update(&peer);
    assert_eq!(
        filter,
        live_and(doc! {
            "sandbox_id": {"$not": {"$type": "array"}},
            "$or": [
                {"sandbox_id": "sandbox"},
                {"canary_admission": {"$exists": false}, "sandbox_id": Bson::Null},
            ],
        })
    );
    let shard = i32::from(sandbox_shard_id("sandbox"));
    assert_eq!(
        plain(&change),
        doc! {"sandbox_id": "sandbox", "shard_id": shard}
    );
}

/// The claim with the accepted values of each field. Null stands for a field that is missing or null.
fn live_and_exact(fields: &[(&str, Vec<Bson>)]) -> Document {
    let mut terms = vec![Bson::Boolean(true)];
    for (path, values) in fields {
        let values = values.iter().map(|value| match value {
            Bson::Null => doc! {"$in": [{"$type": *path}, ["missing", "null"]]},
            value => doc! {"$eq": [*path, {"$literal": value}]},
        });
        terms.push(doc! {"$or": values.collect::<Vec<_>>()}.into());
    }
    live_and(doc! {"$expr": {"$and": terms}})
}

#[tokio::test]
async fn each_pin_is_written_once_before_an_allocation() {
    let none = || vec![Bson::Null];
    let peer = peer(1, None).await;
    let public = claimed!(peer).pin_public_repository("url", "commit").await;
    public.unwrap();
    let pin = doc! {"url": "url", "commit": "commit"};
    let (filter, change) = update(&peer);
    let choices = vec!["repository_choice".into(), "public_repository".into()];
    assert_eq!(
        filter,
        live_and_exact(&[
            ("$sandbox_id", none()),
            ("$repository_commit", none()),
            ("$input.behavior", choices),
            ("$repository_access_pin", none()),
            ("$public_repository", vec![Bson::Null, pin.clone().into()]),
        ])
    );
    assert_eq!(plain(&change), doc! {"public_repository": pin});

    let commit = claimed!(peer).pin_repository_commit("commit").await;
    commit.unwrap();
    let (filter, change) = update(&peer);
    let commits = vec![Bson::Null, "commit".into()];
    assert_eq!(
        filter,
        live_and_exact(&[
            ("$sandbox_id", none()),
            ("$repository_commit", commits.clone()),
        ])
    );
    assert_eq!(plain(&change), doc! {"repository_commit": "commit"});

    let connection: Bson = doc! {"connection": "one"}.into();
    let access = AccessPin {
        owner: "owner",
        commit: "commit",
        value: connection.clone(),
    };
    let access = claimed!(peer).pin_repository_access(access).await;
    access.unwrap();
    let (filter, change) = update(&peer);
    assert_eq!(
        filter,
        live_and_exact(&[
            ("$owner", vec!["owner".into()]),
            ("$sandbox_id", none()),
            ("$public_repository", none()),
            ("$repository_access_pin", vec![Bson::Null, connection]),
            ("$repository_commit", commits),
        ])
    );
    assert_eq!(
        plain(&change),
        doc! {"repository_access_pin": {"connection": "one"}, "repository_commit": "commit"}
    );
}

/// A pin of one kind, with the fields that have to be empty and the values that it may write again.
struct PinCase {
    name: &'static str,
    empty: &'static [&'static str],
    again: Document,
    /// A field that has to hold its value already, and the value.
    needed: Option<(&'static str, &'static str)>,
}

impl PinCase {
    async fn write(
        &self,
        operations: &mongodb::Collection<Operation>,
    ) -> Result<(), OperationError> {
        let claim = ClaimedOperation::<Operation> {
            operations,
            fields: Operation::fields,
            live: live_and(doc! {"$expr": {"$eq": ["$status", "running"]}}),
        };
        match self.name {
            "public" => claim.pin_public_repository("url", "commit").await,
            "commit" => claim.pin_repository_commit("commit").await,
            _ => {
                let access = AccessPin {
                    owner: "owner",
                    commit: "commit",
                    value: doc! {"connection": "one"}.into(),
                };
                claim.pin_repository_access(access).await
            }
        }
    }
}

/// Each condition of a pin is met by the value itself. A list that holds it is another value.
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable replica set"]
async fn a_pin_needs_the_exact_value_in_every_field() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB replica set");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let name = format!("lifecycle_writes_{}", uuid::Uuid::new_v4().simple());
    let db = client.database(&name);
    let rows = db.collection::<Document>(OPERATIONS);
    let base = doc! {
        "_id": "operation", "lease_token": "claim:old:member:3", "status": "running",
        "owner": "owner", "behavior": "repository_choice",
    };
    let store = async |fields: &Document| {
        // The behavior stands inside the input.
        let mut row = fields.clone();
        if let Some(behavior) = row.remove("behavior") {
            row.insert("input", doc! {"behavior": behavior});
        }
        let stored = rows.replace_one(doc! {"_id": "operation"}, &row);
        stored.upsert(true).await.unwrap();
        row
    };
    let with = |field: &str, value: Bson| {
        let mut row = base.clone();
        row.insert(field, value);
        row
    };
    let cases = [
        PinCase {
            name: "public",
            empty: &["sandbox_id", "repository_commit", "repository_access_pin"],
            again: doc! {"public_repository": {"url": "url", "commit": "commit"}},
            needed: Some(("behavior", "repository_choice")),
        },
        PinCase {
            name: "commit",
            empty: &["sandbox_id"],
            again: doc! {"repository_commit": "commit"},
            needed: None,
        },
        PinCase {
            name: "access",
            empty: &["sandbox_id", "public_repository"],
            again: doc! {"repository_access_pin": {"connection": "one"}, "repository_commit": "commit"},
            needed: Some(("owner", "owner")),
        },
    ];
    for case in &cases {
        let mut nulls = base.clone();
        let pinned = case.again.keys().map(String::as_str);
        for field in case.empty.iter().copied().chain(pinned) {
            nulls.insert(field, Bson::Null);
        }
        let mut repeated = base.clone();
        repeated.extend(case.again.clone());
        // A public source is pinned on both behaviors. The other two pins do not read the behavior.
        let public = with("behavior", "public_repository".into());
        for accepted in [&base, &nulls, &repeated, &public] {
            store(accepted).await;
            case.write(&db.collection(OPERATIONS)).await.unwrap();
            let row = rows.find_one(doc! {}).await.unwrap().unwrap();
            for (field, value) in &case.again {
                assert_eq!(row.get(field), Some(value), "{} {accepted}", case.name);
            }
        }

        let list = |value: Bson| Bson::Array(vec![value]);
        let mut refused = vec![with("status", "queued".into())];
        for field in case.empty.iter().copied() {
            refused.push(with(field, "other".into()));
            refused.push(with(field, list(Bson::Null)));
            refused.push(with(field, Bson::Undefined));
        }
        for (field, value) in &case.again {
            let lists = [list(Bson::Null), list(value.clone())];
            for other in ["other".into(), Bson::Undefined].into_iter().chain(lists) {
                refused.push(with(field, other));
            }
        }
        if let Some((field, value)) = case.needed {
            for other in ["other".into(), Bson::Null, list(value.into())] {
                refused.push(with(field, other));
            }
            let mut missing = base.clone();
            missing.remove(field);
            refused.push(missing);
        }
        for fields in refused {
            let row = store(&fields).await;
            lost(case.write(&db.collection(OPERATIONS)).await);
            assert_eq!(rows.find_one(doc! {}).await.unwrap(), Some(row));
        }
    }
    db.drop().await.unwrap();
}

#[tokio::test]
async fn a_renewed_claim_ends_one_lease_later() {
    let peer = peer(1, None).await;
    claimed!(peer).renew().await.unwrap();
    let (filter, change) = update(&peer);
    assert_eq!(filter, live());
    let lease = LEASE.as_millis() as i64;
    assert_eq!(
        computed(&change),
        doc! {"lease_expires_at": {"$add": ["$$NOW", lease]}}
    );
}

#[tokio::test]
async fn an_operation_waits_for_its_connection_without_a_claim() {
    let peer = peer(1, None).await;
    let connection = Bson::Document(doc! {"services": ["$service"]});
    let waiting = claimed!(peer).wait_for_connection(connection).await;
    waiting.unwrap();
    let (filter, change) = update(&peer);
    assert_eq!(filter, live());
    let mut expected = queued(30_000);
    expected.insert("status", "waiting_for_connection");
    expected.insert("connection", doc! {"$literal": {"services": ["$service"]}});
    let change = computed(&change);
    assert_eq!(change.len(), expected.len());
    for (field, value) in expected {
        assert_eq!(change.get(&field), Some(&value), "{field}");
    }
}

#[test]
fn a_success_gives_the_claim_up() {
    let update = success_update("agent", Bson::String("receipt".into()));
    assert_eq!(
        plain(&Bson::Document(update.clone())),
        doc! {
            "status": "succeeded", "phase": "agent_startup",
            "agent_id": "agent", "terminal_receipt": "receipt",
            "lease_token": Bson::Null, "lease_expires_at": Bson::Null, "connection": Bson::Null,
        }
    );
    assert_eq!(
        update.get_document("$unset").unwrap(),
        &doc! {"op_lease.holder": "", "op_lease.member_bound": ""}
    );
    assert_eq!(update.len(), 2);
}

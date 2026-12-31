use super::retained_decisions::agent;
use cma_core_store::agent_failure_pacing::{
    discovery::{
        filtered_pipeline_scoped, marker_probe_filter, ordinary_probe_filter, paced_probe_filter,
        pacing_latest, startup_pipeline, DiscoveryContext, DiscoveryScope,
    },
    StoredReaders,
};
use cma_core_store::CoreStore;
use cma_sandbox_domain::placement::WorkScope;
use layer2_core::{
    sandbox::store::{AgentWorkDiscovery, SandboxStoreError, StartupWorkFilter},
    SandboxId,
};
use mongodb::bson::{doc, Bson, Document};
use std::{collections::BTreeSet, time::SystemTime};

const NOW: &str = "2026-09-05T00:00:00Z";

fn context() -> DiscoveryContext {
    DiscoveryContext {
        inspection_park: false,
        ownership_hints: false,
        hint_time: Bson::String("$$NOW".into()),
        readers: StoredReaders {
            agent: |_| Ok(agent()),
            versions: |_, query| query,
        },
    }
}

fn unstarted() -> Document {
    doc! {
        "record.status": "starting", "op_lease.op_kind": "start_agent",
        "op_lease.op_fence": {"$gt": 0_i64}, "op_lease.phase": "executing",
        "op_lease.owner_member": "unclaimed", "record.requested_stop_reason": Bson::Null,
        "record.work.lease": Bson::Null, "record.work.cleanup_debt.0": {"$exists": false},
    }
}

#[test]
fn probes_read_pending_work_within_the_longest_delay() {
    assert_eq!(pacing_latest(NOW), "2026-09-05T00:05:00Z");
    assert_eq!(pacing_latest("not a time"), "not a time");

    let shared = doc! {
        "document_schema_version": {"$in": [1_i64, 2_i64]}, "work_pending": true,
        "op_lease.op_kind": {"$ne": "start_agent"},
    };
    let mut due = shared.clone();
    due.insert("work_ready_at", doc! {"$lte": NOW});
    assert_eq!(ordinary_probe_filter(NOW, true), due);
    let mut delayed = shared;
    delayed.insert(
        "worker_failure_pacing_v1.until",
        doc! {"$exists": true, "$gt": NOW, "$lte": "later"},
    );
    assert_eq!(paced_probe_filter(NOW, "later", true), delayed);
    assert_eq!(
        marker_probe_filter("a_marker"),
        doc! {"work_pending": true, "op_lease.op_kind": {"$ne": "start_agent"}, "a_marker": {"$exists": true}}
    );
}

#[test]
fn a_startup_hold_excludes_only_unstarted_siblings() {
    let (none_held, held) = (BTreeSet::new(), BTreeSet::from([SandboxId("held".into())]));
    let one = SandboxId("held".into());
    let scope = DiscoveryScope {
        ordinary: true,
        paced: false,
        inspection_park: false,
        ownership_hints: false,
    };
    let pipeline = |startup| {
        let filter = AgentWorkDiscovery::new(&none_held, startup);
        filtered_pipeline_scoped(&context(), NOW, 7, filter, scope)
    };

    let excluded = pipeline(StartupWorkFilter::Exclude(&held));
    let mut closed = unstarted();
    closed.insert("record.sandbox_id", doc! {"$in": ["held"]});
    let first = excluded[0].get_document("$match").unwrap();
    assert_eq!(first.get("$nor"), Some(&Bson::from(vec![closed])));
    assert_eq!(
        excluded[1..],
        [
            doc! {"$sort": {"_id": 1}},
            doc! {"$limit": 7_i64},
            doc! {"$project": {"_id": 1}},
        ]
    );

    let probed = pipeline(StartupWorkFilter::Probe(&one));
    let first = probed[0].get_document("$match").unwrap();
    for (field, value) in unstarted() {
        assert_eq!(first.get(&field), Some(&value), "{field}");
    }
    assert_eq!(first.get_str("record.sandbox_id").unwrap(), "held");
    assert!(!first.contains_key("$nor"));
}

#[test]
fn delayed_work_is_matched_against_its_stored_hint() {
    let scope = DiscoveryScope {
        ordinary: false,
        paced: true,
        inspection_park: false,
        ownership_hints: false,
    };
    let nothing = BTreeSet::new();
    let filter = AgentWorkDiscovery::new(&nothing, StartupWorkFilter::All);
    let pipeline = filtered_pipeline_scoped(&context(), NOW, 7, filter, scope);
    let first = pipeline[0].get_document("$match").unwrap();
    let conditions = first
        .get_document("$expr")
        .and_then(|all| all.get_array("$and"))
        .unwrap();
    let reattachable = conditions[1]
        .as_document()
        .and_then(|all| all.get_array("$and").ok())
        .unwrap();
    assert_eq!(
        reattachable[0],
        Bson::from(doc! {"$in": ["$record.status", ["ready", "working", "waiting_approval"]]})
    );
    assert_eq!(reattachable.len(), 7);
    assert!(conditions.contains(&Bson::from(
        doc! {"$lte": ["$worker_failure_pacing_v1.until", "2026-09-05T00:05:00Z"]}
    )));
}

#[test]
fn a_startup_page_frees_the_work_of_ended_members() {
    let (none_held, held) = (BTreeSet::new(), BTreeSet::from([SandboxId("held".into())]));
    let one = SandboxId("held".into());
    let scope = WorkScope {
        member_instance_id: "member",
        protocol: 1,
        buckets: &[2, 9],
        placement_revision: 4,
    };
    let page = |ended: &[String], startup| {
        let filter = AgentWorkDiscovery::new(&none_held, startup);
        startup_pipeline(true, &scope, SystemTime::UNIX_EPOCH, None, 7, filter, ended)
    };
    let expired = doc! {"$lte": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]};
    let lease = |pipeline: &[Document]| {
        pipeline[0]
            .get_document("$match")
            .and_then(|first| first.get_document("$expr"))
            .and_then(|all| all.get_array("$and"))
            .unwrap()[3]
            .clone()
    };
    let foreign = |pipeline: &[Document]| {
        pipeline[1]
            .get_document("$lookup")
            .and_then(|join| join.get_array("pipeline"))
            .unwrap()[0]
            .as_document()
            .and_then(|stage| stage.get_document("$match").ok())
            .and_then(|condition| condition.get("instance_id").cloned())
            .unwrap()
    };

    let none = page(&[], StartupWorkFilter::Exclude(&held));
    assert_eq!(lease(&none), Bson::from(expired.clone()));
    assert_eq!(
        foreign(&none),
        Bson::from(doc! {"$type": "string", "$ne": "member"})
    );
    let mut waiting = unstarted();
    waiting.insert(
        "$expr",
        doc! {"$gt": ["$op_lease.deadline_at_ms", {"$toLong": "$$NOW"}]},
    );
    let mut closed = waiting.clone();
    closed.insert("sandbox_id", doc! {"$in": ["held"]});
    let first = none[0].get_document("$match").unwrap();
    assert_eq!(first.get("$nor"), Some(&Bson::from(vec![closed])));

    let ended = page(&["ended".into()], StartupWorkFilter::Probe(&one));
    assert_eq!(
        lease(&ended),
        Bson::from(doc! {"$or": [expired, {"$in": ["$op_lease.owner_member", ["ended"]]}]})
    );
    assert_eq!(
        foreign(&ended),
        Bson::from(doc! {"$type": "string", "$nin": ["member", "ended"]})
    );
    let first = ended[0].get_document("$match").unwrap();
    assert_eq!(first.get("$and"), Some(&Bson::from(vec![waiting])));
    assert_eq!(first.get_str("sandbox_id").unwrap(), "held");
    assert_eq!(
        ended[ended.len() - 2],
        doc! {"$limit": 8_i64},
        "one row more shows that another page exists"
    );
}

#[tokio::test]
async fn an_unreachable_store_keeps_the_driver_text() {
    let mut options = mongodb::options::ClientOptions::parse("mongodb://127.0.0.1:1/")
        .await
        .unwrap();
    options.server_selection_timeout = Some(std::time::Duration::from_millis(50));
    let client = mongodb::Client::with_options(options).unwrap();
    let store = CoreStore::new(client.database("unreachable_fixture"));
    let id = agent().id;
    let text = |error| match error {
        SandboxStoreError::Unavailable(text) => text,
        other => panic!("{other:?}"),
    };

    let probe = store.probe_agent_work(&context(), NOW, true).await;
    assert!(text(probe.unwrap_err()).contains("127.0.0.1:1"));
    let parked = store.inspection_parked(true, &id).await;
    assert!(text(parked.unwrap_err()).contains("127.0.0.1:1"));
    // Disabled parking needs no read at all.
    assert_eq!(store.inspection_parked(false, &id).await, Ok(false));
    let mut session = client.start_session().await.unwrap();
    let hint = store
        .agent_at_hint_time(&id, Bson::String("$$NOW".into()), &mut session)
        .await;
    assert!(text(hint.unwrap_err()).contains("127.0.0.1:1"));
}

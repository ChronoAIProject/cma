//! The API, lane controller, target reconciler and lifecycle worker lease use one replica set.
//! Only the provider watch and its requests are simulated.
mod fixture;
mod settle_preparing;
mod stale_drain;

use axum::http::StatusCode;
use cma_service_migrations::warm_pool_v2::{LANE_RELEASES, WARM_POOL_TARGETS_V2};
use layer2_core::SubjectId;
use layer3_adapter::SandboxCapacity;
use serde_json::Value;

use super::fakes::{configuration, image, isolation, spec, MEMBER};
use crate::{
    store::warm_pools_v2::{
        insert_provisioning_sandbox, synthetic_op_ctx, EnsureColdTargetInput, Op1BClaimGuardInput,
        WarmPoolV2Store, WritablePoolShape,
    },
    warm_pools_v2::ports::{now_ms, PoolStore},
};
use fixture::{Fixture, LANE};

fn capacity(cpu_millis: u32) -> SandboxCapacity {
    SandboxCapacity {
        cpu_millis,
        memory_mib: 4096,
    }
}

async fn created(f: &Fixture, cpu: u32, key: &str) -> String {
    let (status, body) = f.create(cpu, key).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    body["id"].as_str().unwrap().to_owned()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn replacing_the_enabled_pool_disables_it_and_records_one_selection() {
    let f = Fixture::start().await;
    let old = f.seed_serving().await;
    let before = f.rows("operation_claims").await.len();
    let (status, selected) = f.create(2000, "replace").await;
    assert_eq!(status, StatusCode::ACCEPTED, "{selected}");
    let disabled = &selected["disabled_pool"];
    assert_eq!(disabled["id"], old);
    assert_eq!(disabled["target_replicas"], 2);
    assert_eq!(disabled["ready_replicas"], 2);
    let previous = f.store.pool_target(&old).await.unwrap().unwrap();
    assert_eq!(
        disabled["cpu_millis"],
        previous.configuration.spec.cpu_millis
    );
    assert_eq!(
        disabled["memory_mib"],
        previous.configuration.spec.memory_mib
    );
    assert_eq!(previous.target.target_replicas, 0);
    assert_eq!(previous.target.operator_replicas, Some(0));
    assert_eq!(
        f.lane().await.active_default_pool_id.as_deref(),
        selected["id"].as_str()
    );
    let events = f.rows("operation_claims").await;
    assert_eq!(events.len(), before + 1);
    assert!(events.iter().any(|e| e
        .get_document("disabled_pool")
        .is_ok_and(|d| d.get_str("id").ok() == Some(old.as_str()))));
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn rejected_target_insert_aborts_the_preceding_disable_and_receipt() {
    use mongodb::bson::doc;
    let f = Fixture::start().await;
    f.seed_serving().await;
    // Reject only the submitted target, after the predecessor's zero-target write.
    f.db.run_command(
        doc! {"collMod":WARM_POOL_TARGETS_V2,"validator":{"target_replicas":{"$ne":7}}},
    )
    .await
    .unwrap();
    let collections = [LANE_RELEASES, WARM_POOL_TARGETS_V2, "operation_claims"];
    let mut before = Vec::new();
    for name in collections {
        before.push(f.rows(name).await);
    }
    let (status, body) = fixture::send(
        &f.admin,
        axum::http::Method::POST,
        fixture::POOLS,
        "fault",
        serde_json::json!({"cpu_millis":2000,"memory_mib":4096,"target_replicas":7}),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    for (name, snapshot) in collections.into_iter().zip(before) {
        assert_eq!(f.rows(name).await, snapshot, "{name}");
    }
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn selection_replay_returns_its_original_result_after_a_later_replacement() {
    let f = Fixture::start().await;
    f.seed_serving().await;
    let (status, first) = f.create(2050, "first").await;
    assert_eq!(status, StatusCode::ACCEPTED, "{first}");
    let second = created(&f, 3000, "second").await;
    let receipts = f.rows("operation_claims").await;
    let first_receipt = receipts
        .iter()
        .find(|r| r.get_str("pool_id").ok() == first["id"].as_str())
        .unwrap();
    assert_eq!(first_receipt.get_str("admin_state").unwrap(), "settled");
    assert!(first_receipt.get_datetime("expires_at").is_ok());
    assert!(first_receipt.get_str("superseded_by").is_ok());
    let collections = [LANE_RELEASES, WARM_POOL_TARGETS_V2, "operation_claims"];
    let mut before = Vec::new();
    for name in collections {
        before.push(f.rows(name).await);
    }
    let (status, replay) = f.create(2050, "first").await;
    assert!(
        matches!(status, StatusCode::OK | StatusCode::ACCEPTED),
        "{replay}"
    );
    assert_eq!(replay, first);
    assert_eq!(
        f.lane().await.active_default_pool_id.as_deref(),
        Some(second.as_str())
    );
    for (name, snapshot) in collections.into_iter().zip(before) {
        assert_eq!(f.rows(name).await, snapshot);
    }
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn selecting_an_earlier_disabled_definition_reuses_its_record() {
    let f = Fixture::start().await;
    f.seed_serving().await;
    let a = created(&f, 2500, "a").await;
    let b = created(&f, 3500, "b").await;
    let count = f.rows(WARM_POOL_TARGETS_V2).await.len();
    let (status, again) = f.create(2500, "a-again").await;
    assert_eq!(status, StatusCode::ACCEPTED, "{again}");
    assert_eq!(again["id"], a);
    assert_eq!(again["disabled_pool"]["id"], b);
    let (status, same) = f.create(2500, "a-same").await;
    assert_eq!(status, StatusCode::ACCEPTED, "{same}");
    assert_eq!(same["id"], a);
    assert!(same["disabled_pool"].is_null());
    assert_eq!(f.rows(WARM_POOL_TARGETS_V2).await.len(), count);
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn machine_replacement_disables_only_its_own_runtime() {
    let f = Fixture::start().await;
    let standard = f.seed_serving().await;
    let machine = |cpu, key| {
        fixture::send(
            &f.admin,
            axum::http::Method::POST,
            fixture::POOLS,
            key,
            serde_json::json!({"runtime":"machine","cpu_millis":cpu,"memory_mib":4096,"target_replicas":2}),
        )
    };
    let (status, old) = machine(3000, "machine-a").await;
    assert_eq!(status, StatusCode::ACCEPTED, "{old}");
    let (status, new) = machine(4000, "machine-b").await;
    assert_eq!(status, StatusCode::ACCEPTED, "{new}");
    assert_eq!(new["disabled_pool"]["id"], old["id"]);
    let (_, list) = fixture::send(
        &f.admin,
        axum::http::Method::GET,
        fixture::POOLS,
        "list",
        Value::Null,
    )
    .await;
    assert_eq!(list["default_selectable_pool_id"], standard);
    assert_eq!(list["machine_selectable_pool_id"], new["id"]);
    assert_eq!(
        f.store
            .pool_target(old["id"].as_str().unwrap())
            .await
            .unwrap()
            .unwrap()
            .target
            .target_replicas,
        0
    );
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn replacing_the_pool_routes_the_next_agent_claim_to_the_new_size() {
    let f = Fixture::start().await;
    f.seed_serving().await;
    let id = created(&f, 2000, "next").await;
    let (size, admitted_image) = f.agent("fresh-agent").await;
    f.reconcile(&id).await;
    f.control.set_ready(&id, 2);
    f.reconcile(&id).await;
    assert_eq!(
        size,
        capacity(2000),
        "admitted Agent must use the selected pool size"
    );
    let release = admitted_image.expect("admitted Agent must pin the selected image");
    let mut admitted = spec(&release, size.cpu_millis, size.memory_mib);
    admitted.image = layer3_adapter::released_image(release);
    let plan = configuration(admitted);
    let selected = f
        .mongo
        .resolve_writable_pool_for_shape(LANE, &plan)
        .await
        .unwrap();
    let WritablePoolShape::Live {
        pool_id,
        active: true,
    } = selected
    else {
        panic!("expected the new pool, got {selected:?}")
    };
    let now = now_ms();
    let ctx = synthetic_op_ctx(
        "sbx_fixture",
        "create:sbx_fixture",
        MEMBER,
        now,
        now + 60_000,
    );
    insert_provisioning_sandbox(&f.db, &ctx, "owner").await;
    let receipt = f
        .mongo
        .tx_select_pool_and_guard_claim(&Op1BClaimGuardInput {
            ctx,
            owner_id: SubjectId::new("owner"),
            pool_id,
            allow_cold_fallback_activation: false,
            now_ms: now,
        })
        .await
        .unwrap();
    assert_eq!(receipt.pool_id, id);
    assert_eq!(
        f.store
            .pool_target(&id)
            .await
            .unwrap()
            .unwrap()
            .target
            .active_claims,
        1
    );
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn an_active_cold_pool_serves_before_a_newer_one() {
    use mongodb::bson::{doc, Document};
    let f = Fixture::start().await;
    let plan = configuration(spec(&image(LANE, 1), 2000, 4096));
    for generation in [1, 9] {
        f.mongo
            .tx_ensure_on_demand_cold_target(&EnsureColdTargetInput {
                pool_id: format!("cold-{generation}"),
                lane: LANE,
                image: plan.spec.image.uri.clone(),
                isolation_profile_sha256: isolation(),
                configuration: Some(configuration(plan.spec.with_generation(generation))),
                idle_ttl_ms: None,
                op_id: format!("cold-op-{generation}"),
                owner_member: MEMBER.into(),
                now_ms: now_ms(),
            })
            .await
            .unwrap();
    }
    let targets = f.db.collection::<Document>(WARM_POOL_TARGETS_V2);
    let live = |id: &str, active| WritablePoolShape::Live {
        pool_id: id.into(),
        active,
    };
    let next = WritablePoolShape::Absent {
        next_generation: 10,
    };
    // The cursor gives both rows in the same order each time, so the winner is once the first and once the last.
    for (first, last, expected) in [
        ("active", "preparing", live("cold-1", true)),
        ("preparing", "active", live("cold-9", true)),
        ("preparing", "preparing", live("cold-9", false)),
        ("preparing", "draining", live("cold-1", false)),
        ("removing", "retired", WritablePoolShape::Transitioning),
        ("retired", "retired", next.clone()),
    ] {
        for (id, status) in [("cold-1", first), ("cold-9", last)] {
            targets
                .update_one(doc! {"_id":id}, doc! {"$set":{"status":status}})
                .await
                .unwrap();
        }
        let answer = f.mongo.resolve_writable_pool_for_shape(LANE, &plan).await;
        assert_eq!(answer.unwrap(), expected, "{first} and {last}");
    }
    // The other lane cannot use these targets, but their generations stay taken.
    let other = f
        .mongo
        .resolve_writable_pool_for_shape(layer2_core::warm_pool::WarmPoolLane::Machine, &plan)
        .await;
    assert_eq!(other.unwrap(), next);
    // The selected default answers as soon as it is read. A damaged target after it is not decoded, without a default it is.
    let selected = targets
        .update_one(
            doc! {"_id":"cold-1"},
            doc! {"$set":{"status":"active", "mode":"lane_default", "target_replicas":1_i64}},
        )
        .await
        .unwrap();
    assert_eq!(selected.matched_count, 1);
    let malformed = targets
        .update_one(doc! {"_id":"cold-9"}, doc! {"$set":{"status":"damaged"}})
        .bypass_document_validation(true)
        .await
        .unwrap();
    assert_eq!(malformed.matched_count, 1);
    let releases = f.db.collection::<Document>(LANE_RELEASES);
    for (selected, serves) in [(Some("cold-1"), true), (None, false)] {
        let written = releases
            .update_one(
                doc! {"_id":LANE.as_str()},
                doc! {"$set":{"active_default_pool_id":selected}},
            )
            .await
            .unwrap();
        assert_eq!(written.matched_count, 1);
        let answer = f.mongo.resolve_writable_pool_for_shape(LANE, &plan).await;
        if serves {
            assert_eq!(answer.unwrap(), live("cold-1", true));
        } else {
            assert!(matches!(
                answer,
                Err(crate::store::warm_pools_v2::WarmPoolV2StoreError::Invalid("status"))
            ));
        }
    }
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn restarted_admission_uses_last_selected_size_while_disabled() {
    let f = Fixture::start().await;
    let old = f.seed_serving().await;
    f.disable(&old).await;
    let id = created(&f, 2500, "last-size").await;
    f.reconcile(&id).await;
    f.reconcile(&id).await;
    f.disable(&id).await;
    // agent() opens a new lifecycle store and facade using their process bootstrap size.
    let (size, _) = f.agent("after-restart").await;
    assert_eq!(
        size,
        capacity(2500),
        "restart must preserve the last selected size with no enabled pool"
    );
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn image_release_stages_selected_size_and_explicit_zero() {
    let f = Fixture::start().await;
    let old = f.seed_serving().await;
    f.disable(&old).await;
    let id = created(&f, 2250, "last-size").await;
    f.reconcile(&id).await;
    f.reconcile(&id).await;
    f.disable(&id).await;
    let candidate = f.stage(2).await;
    let row = f.store.pool_target(&candidate).await.unwrap().unwrap();
    let planned = row.configuration.spec;
    assert_eq!(
        (
            planned.cpu_millis,
            planned.memory_mib,
            row.target.target_replicas
        ),
        (2250, 4096, 0)
    );
    assert_eq!(planned.image.uri, image(LANE, 2));
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn concurrent_creates_serialize_and_both_get_a_receipt() {
    let f = Fixture::start().await;
    let original = f.seed_serving().await;
    let before = f.rows("operation_claims").await.len();
    let ((sa, a), (sb, b)) =
        tokio::join!(f.create(2000, "contender-a"), f.create(3000, "contender-b"));
    assert_eq!(sa, StatusCode::ACCEPTED, "{a}");
    assert_eq!(sb, StatusCode::ACCEPTED, "{b}");
    let (first, last) = if a["disabled_pool"]["id"] == original {
        (a, b)
    } else {
        (b, a)
    };
    assert_eq!(first["disabled_pool"]["id"], original);
    assert_eq!(last["disabled_pool"]["id"], first["id"]);
    assert_eq!(
        f.lane().await.active_default_pool_id.as_deref(),
        last["id"].as_str()
    );
    assert_eq!(f.rows("operation_claims").await.len(), before + 2);
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn agent_racing_a_selection_captures_one_complete_size_and_image() {
    let f = Fixture::start().await;
    let old = f.seed_serving().await;
    f.disable(&old).await;
    let initial = created(&f, 2250, "first").await;
    f.reconcile(&initial).await;
    f.reconcile(&initial).await;
    f.disable(&initial).await;
    // CD has prepared the next image at the old size. A fresh admission can
    // observe either side of its switch or the subsequent operator create.
    let candidate = f.stage(2).await;
    f.reconcile(&candidate).await;
    let commit_changes = async {
        f.release_step(2).await;
        assert_eq!(
            f.lane().await.active_default_pool_id.as_deref(),
            Some(candidate.as_str())
        );
        created(&f, 3500, "second").await;
    };
    let (agent, ()) = tokio::join!(f.agent("racing-agent"), commit_changes);
    let old_image = Some(image(LANE, 1));
    let new_image = Some(image(LANE, 2));
    assert!(
        [
            (capacity(2250), old_image),
            (capacity(2250), new_image.clone()),
            (capacity(3500), new_image.clone())
        ]
        .contains(&agent),
        "unexpected admission {agent:?}"
    );
    assert_eq!(
        f.agent("after-selection").await,
        (capacity(3500), new_image)
    );
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn a_bound_legacy_definition_keeps_its_identity_across_replacement() {
    use mongodb::bson::{doc, Document};
    let f = Fixture::start().await;
    let old = f.seed_serving().await;
    let prior = f.store.pool_target(&old).await.unwrap().unwrap();
    let spec = &prior.configuration.spec;
    assert!(prior.binding.is_some());
    f.db.collection::<Document>(WARM_POOL_TARGETS_V2)
        .update_one(doc! {"_id":&old}, doc! {"$unset":{"configuration":""}})
        .await
        .unwrap();
    let next = created(&f, 2000, "new").await;
    let (status,restored)=fixture::send(&f.admin, axum::http::Method::POST, fixture::POOLS,"reselect",
        serde_json::json!({"cpu_millis":spec.cpu_millis,"memory_mib":spec.memory_mib,"target_replicas":2})).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{restored}");
    assert_eq!(restored["id"], old);
    assert_eq!(restored["disabled_pool"]["id"], next);
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn resizing_the_selected_pool_stamps_it_with_the_lane_sequence() {
    use layer2_core::warm_pool::WarmPoolMode;
    let f = Fixture::start().await;
    let id = f.seed_serving().await;
    for replicas in [3_u32, 0] {
        let revision = f.store.pool_target(&id).await.unwrap().unwrap().revision;
        let before = f.lane().await.release_seq;
        let (status, body) = fixture::send(
            &f.admin,
            axum::http::Method::PUT,
            &format!("{}/{id}", fixture::POOLS),
            &format!("resize-{replicas}"),
            serde_json::json!({"expected_revision":revision,"target_replicas":replicas}),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");
        let lane = f.lane().await;
        assert_eq!(lane.active_operator_replicas, Some(replicas));
        assert_eq!(lane.release_seq, before + 1);
        let row = f.store.pool_target(&id).await.unwrap().unwrap();
        assert_eq!(
            row.target.release_seq, lane.release_seq,
            "the selected target must carry the sequence of its selection"
        );
        assert_eq!(
            (row.target.mode, row.target.target_replicas),
            (WarmPoolMode::LaneDefault, replicas)
        );
    }
    f.db.drop().await.unwrap();
}

async fn resized(f: &Fixture, id: &str, key: &str, revision: u64, replicas: u32) -> StatusCode {
    let (status, _) = fixture::send(
        &f.admin,
        axum::http::Method::PUT,
        &format!("{}/{id}", fixture::POOLS),
        key,
        serde_json::json!({"expected_revision":revision,"target_replicas":replicas}),
    )
    .await;
    status
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn a_new_size_of_the_selected_pool_drains_the_staged_candidate() {
    use layer2_core::warm_pool::WarmPoolStatus;
    let f = Fixture::start().await;
    let id = f.seed_serving().await;
    let candidate = f.stage(2).await;
    let selected = f.store.pool_target(&id).await.unwrap().unwrap();
    let staged = f.store.pool_target(&candidate).await.unwrap().unwrap();
    let before = f.rows(WARM_POOL_TARGETS_V2).await;

    // A stale revision and a target that the lane has not selected change nothing.
    let stale = resized(&f, &id, "stale", selected.revision + 1, 3).await;
    assert_eq!(stale, StatusCode::CONFLICT);
    let grown = staged.target.target_replicas + 1;
    let unselected = resized(&f, &candidate, "unselected", staged.revision, grown).await;
    assert_eq!(unselected, StatusCode::CONFLICT);
    assert_eq!(f.rows(WARM_POOL_TARGETS_V2).await, before);
    assert_eq!(f.lane().await.candidate.unwrap().pool_id, candidate);

    let accepted = resized(&f, &id, "grow", selected.revision, 3).await;
    assert_eq!(accepted, StatusCode::ACCEPTED);
    assert!(f.lane().await.candidate.is_none());
    let drained = f.store.pool_target(&candidate).await.unwrap().unwrap();
    assert_eq!(
        (drained.target.status, drained.target.target_replicas),
        (WarmPoolStatus::Draining, 0)
    );
    let row = f.store.pool_target(&id).await.unwrap().unwrap();
    assert_eq!(row.target.target_replicas, 3);
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn a_selection_past_a_retired_generation_is_not_restaged_by_the_lane() {
    use layer2_core::warm_pool::WarmPoolStatus;
    use mongodb::bson::{doc, Document};
    let f = Fixture::start().await;
    f.seed_serving().await;
    let first = created(&f, 2000, "generation-zero").await;
    created(&f, 3000, "replacement").await;
    f.db.collection::<Document>(WARM_POOL_TARGETS_V2)
        .update_one(doc! {"_id":&first}, doc! {"$set":{"status":"retired"}})
        .await
        .unwrap();
    let selected = created(&f, 2000, "generation-one").await;
    let row = f.store.pool_target(&selected).await.unwrap().unwrap();
    assert_ne!(selected, first);
    assert_eq!(row.configuration.spec.generation, 1);
    assert_eq!(row.target.status, WarmPoolStatus::Preparing);

    // The admin write wakes the lane controller before the provider reports the new pool.
    f.release_step(1).await;
    let lane = f.lane().await;
    assert!(
        lane.candidate.is_none(),
        "the lane must not stage its own selection: {:?}",
        lane.candidate
    );
    assert_eq!(
        lane.active_default_pool_id.as_deref(),
        Some(selected.as_str())
    );
    let row = f.store.pool_target(&selected).await.unwrap().unwrap();
    assert_eq!(row.target.release_seq, lane.release_seq);
    assert_eq!(row.target.status, WarmPoolStatus::Preparing);
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn inventory_reads_the_runtime_pointer_and_target_at_one_cluster_time() {
    use mongodb::{
        bson::Document,
        event::{command::CommandEvent, EventHandler},
        options::ClientOptions,
    };
    use std::sync::{Arc, Mutex};
    let commands = Arc::new(Mutex::new(Vec::<Document>::new()));
    let observed = commands.clone();
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(e) = event {
            if matches!(
                e.command
                    .get_str("find")
                    .or_else(|_| e.command.get_str("aggregate"))
                    .ok(),
                Some(LANE_RELEASES | WARM_POOL_TARGETS_V2)
            ) {
                observed.lock().unwrap().push(e.command);
            }
        }
    }));
    let f = Fixture::with_client(mongodb::Client::with_options(options).unwrap()).await;
    f.seed_serving().await;
    let selected = created(&f, 2000, "second").await;
    commands.lock().unwrap().clear();
    let (status, list) = fixture::send(
        &f.admin,
        axum::http::Method::GET,
        fixture::POOLS,
        "list",
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["default_selectable_pool_id"], selected);
    assert_eq!(list["default_cpu_millis"], 2000);
    assert_eq!(list["default_memory_mib"], 4096);
    assert_eq!(list["default_config_sha256"], selected);
    let reads = std::mem::take(&mut *commands.lock().unwrap());
    assert_eq!(reads.len(), 2);
    assert!(reads[0].contains_key("lsid"));
    assert_eq!(
        reads[0].get("lsid"),
        reads[1].get("lsid"),
        "the pointer and targets must share a snapshot session"
    );
    for read in &reads {
        assert_eq!(
            read.get_document("readConcern")
                .unwrap()
                .get_str("level")
                .unwrap(),
            "snapshot"
        );
    }
    assert!(
        reads[1]
            .get_document("readConcern")
            .unwrap()
            .get_timestamp("atClusterTime")
            .is_ok(),
        "the second read must use the snapshot established by the first"
    );
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn pool_claim_diagnostics_preserve_rows_and_forward_the_same_error() {
    use cma_service_migrations::warm_pool_v2::POOL_CLAIM_LEASES;
    use layer2_core::SandboxId;
    use mongodb::bson::{doc, Document};

    use crate::{
        store::{
            outbox_debts::{PoolClaimDiagnostic, WriterError},
            warm_pools_v2::{PreparedRefillGuardInput, WarmPoolV2StoreError},
        },
        warm_pools_v2::ports::WarmPoolV2Error,
    };

    let fixture = Fixture::start().await;
    let pool = fixture.seed_serving().await;
    let receipt = fixture
        .mongo
        .tx_select_pool_for_prepared_refill(&PreparedRefillGuardInput {
            sandbox_id: SandboxId("sbx-diagnostic-fixture".into()),
            op_id: "refill-fixture".into(),
            op_fence: 1,
            generation: 1,
            pool_id: pool.clone(),
            now_ms: now_ms(),
        })
        .await
        .unwrap();
    assert_eq!(
        fixture
            .store
            .pending_claim_diagnostics(&pool)
            .await
            .unwrap(),
        [PoolClaimDiagnostic {
            guard_id: receipt.debt_key,
            origin_operation_kind: "prepared_refill",
            cleanup_outcome: "guard_pending",
            cleanup_error: None,
        }]
    );
    assert!(fixture
        .store
        .pending_claim_diagnostics("another-pool")
        .await
        .unwrap()
        .is_empty());

    fixture
        .db
        .collection::<Document>(POOL_CLAIM_LEASES)
        .update_one(
            doc! {"_id": receipt.claim_key},
            doc! {"$set": {"op_fence": -1_i64}},
        )
        .bypass_document_validation(true)
        .await
        .unwrap();
    assert!(matches!(
        fixture.mongo.pending_claim_diagnostics(&pool).await,
        Err(WarmPoolV2StoreError::Outbox(WriterError::Invalid(
            "pool claim fence"
        )))
    ));
    assert!(
        matches!(fixture.store.pending_claim_diagnostics(&pool).await,
        Err(WarmPoolV2Error::Store(message))
        if message == "outbox debt write failed: outbox identity or payload is invalid: pool claim fence")
    );
    fixture.db.drop().await.unwrap();
}

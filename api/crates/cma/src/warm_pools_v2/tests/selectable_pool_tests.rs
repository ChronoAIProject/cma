//! The API, lane controller, target reconciler and lifecycle worker lease use one replica set.
//! Only the provider watch and its requests are simulated.
mod fixture;

use axum::http::StatusCode;
use cma_service_migrations::warm_pool_v2::{LANE_RELEASES, WARM_POOL_TARGETS_V2};
use layer2_core::SubjectId;
use layer3_adapter::SandboxCapacity;
use serde_json::Value;

use super::fakes::{configuration, image, spec, MEMBER};
use crate::{
    store::warm_pools_v2::{
        insert_provisioning_sandbox, synthetic_op_ctx, Op1BClaimGuardInput, WarmPoolV2Store,
        WritablePoolShape,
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
async fn enabled_pool_refuses_create_without_writing_anything() {
    let f = Fixture::start().await;
    f.seed_serving().await;
    let collections = [LANE_RELEASES, WARM_POOL_TARGETS_V2, "operation_claims"];
    let mut before = Vec::new();
    for collection in collections {
        before.push(f.rows(collection).await);
    }
    let (status, body) = f.create(2000, "refused").await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "warm_pool_active");
    assert_eq!(body["detail"], "Disable the current pool first.");
    for (collection, snapshot) in collections.into_iter().zip(before) {
        assert_eq!(f.rows(collection).await, snapshot, "{collection}");
    }
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn disabling_then_creating_a_size_routes_the_next_agent_claim_to_that_pool() {
    let f = Fixture::start().await;
    let old = f.seed_serving().await;
    f.disable(&old).await;
    let id = created(&f, 2000, "next").await;
    f.reconcile(&id).await;
    f.control.set_ready(&id, 2);
    f.reconcile(&id).await;
    let (size, admitted_image) = f.agent("fresh-agent").await;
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
async fn simultaneous_creates_commit_one_slot_and_one_receipt() {
    let f = Fixture::start().await;
    let old = f.seed_serving().await;
    f.disable(&old).await;
    let before = f.rows("operation_claims").await.len();
    let (a, b) = tokio::join!(f.create(2000, "contender-a"), f.create(3000, "contender-b"));
    let attempts = [a, b];
    let winners: Vec<&Value> = attempts
        .iter()
        .filter(|(s, _)| *s == StatusCode::ACCEPTED)
        .map(|(_, b)| b)
        .collect();
    assert_eq!(winners.len(), 1, "{attempts:?}");
    assert!(attempts
        .iter()
        .any(|(s, b)| *s == StatusCode::CONFLICT && b["code"] == "warm_pool_active"));
    assert_eq!(
        f.lane().await.active_default_pool_id.as_deref(),
        winners[0]["id"].as_str()
    );
    assert_eq!(f.rows("operation_claims").await.len(), before + 1);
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

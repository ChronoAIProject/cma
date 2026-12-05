//! Contract and resilience tests for 0-LIST `PoolReflectorCache` (Table 8.2 #2 & Guardrail 4).
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use tokio::sync::Notify;

use super::fixture::{prefix, Fixture};
use super::fixture_watch::WatchScript;
use super::network_policy_tests::policy;
use super::tests::spec;
use super::{
    isolation_profile_sha256, model, NativePoolControlV2, NativePoolPodPolicy, NativePoolSpec,
    PoolFenceMetadata, PoolReconcileSpec, PoolReflectorCache,
};
use crate::HomeVolumeMode;

fn v2_spec(tag: char) -> NativePoolSpec {
    let mut s = spec();
    s.image.uri = format!(
        "registry.example/runtime@sha256:{}",
        tag.to_string().repeat(64)
    );
    s.home.mode = HomeVolumeMode::NativeVctFullHomeV2;
    s.home.template_name.clear();
    s.home.template_generation.clear();
    s.image.labels.insert(
        crate::runtime_bootstrap::RUNTIME_HOME_LAYOUT_LABEL.into(),
        "2".into(),
    );
    s
}

#[tokio::test]
async fn steady_state_select_inventory_and_static_netpol_execute_zero_http_and_zero_lists() {
    let mut fixture = Fixture::new().await;
    let p = policy("10.254.0.0/16");
    fixture.client.config.template_network_policy = Some(p.clone());
    let s = v2_spec('a');
    let pod_policy = NativePoolPodPolicy::from(&fixture.client.config);
    let config_sha256 = model::digest(&fixture.client.config, &s).unwrap();

    let created = fixture
        .client
        .reconcile_pool_target_v2(&PoolReconcileSpec {
            config_sha256: config_sha256.clone(),
            spec: s.clone(),
            pod_policy: pod_policy.clone(),
            target_replicas: 2,
            fence: PoolFenceMetadata {
                op_id: "op-init".into(),
                op_fence: 3,
                release_seq: 1,
            },
        })
        .await
        .unwrap();
    // Mark pool observed + 2 ready spares in mock K8s state.
    fixture.edit("sandboxwarmpools", &created.binding.name, |row| {
        row["status"] = json!({"observedGeneration": 1, "readyReplicas": 2});
    });

    // Inject one corrupt foreign/invalid pool row to verify isolation of healthy pools.
    fixture.state.lock().unwrap().rows.insert(
        format!("{}/sandboxwarmpools/cma-pool-corrupt", prefix()),
        json!({
            "apiVersion": super::API_VERSION,
            "kind": "SandboxWarmPool",
            "metadata": {
                "name": "cma-pool-corrupt",
                "namespace": "cma-test",
                "uid": "corrupt-uid",
                "resourceVersion": "99",
                "labels": { super::OWNER_LABEL: "cma-test" },
                "annotations": { super::DEFINITION_ANNOTATION: "{bad-json" }
            },
            "spec": {"replicas": 1, "sandboxTemplateRef": {"name": "missing-tmpl"}}
        }),
    );

    let handle =
        PoolReflectorCache::spawn(fixture.kubernetes.clone(), fixture.client.config.clone());
    assert!(
        handle
            .cache()
            .wait_initial_sync(Duration::from_secs(2))
            .await
    );
    let cache = Arc::new(handle.cache());
    let v2_pools = fixture.client.clone().with_reflector_cache(cache.clone());

    // Clear all startup HTTP calls; steady-state reads MUST emit strictly 0 HTTP / 0 LIST calls!
    fixture.state.lock().unwrap().calls.clear();
    fixture.state.lock().unwrap().list_queries.clear();

    for _ in 0..50 {
        let selected = v2_pools.select_cached(&config_sha256).unwrap();
        assert_eq!(selected.name, created.binding.name);
        let view = v2_pools.get_cached_pool(&config_sha256).unwrap();
        assert_eq!(view.op_fence, Some(3));
        assert_eq!(view.status.ready_replicas, 2);
        let inv = v2_pools.inventory_cached().unwrap();
        assert_eq!(inv.len(), 1);
        assert_eq!(inv[0].binding.name, created.binding.name);
        v2_pools
            .verify_explicit_template_policy(&created.binding)
            .await
            .unwrap();
    }

    assert!(
        fixture.state.lock().unwrap().calls.is_empty(),
        "steady-state hot path must perform 0 K8s HTTP calls"
    );
    assert!(fixture.state.lock().unwrap().list_queries.is_empty());
    assert!(cache
        .get_static_netpol(&isolation_profile_sha256(&p).unwrap())
        .is_some());
    assert!(!cache.is_pool_absent("cma-pool-corrupt"));
    handle.shutdown();
}

#[tokio::test]
async fn reflector_handles_bookmark_410_gone_and_live_delta_events_without_dropping_snapshot() {
    let fixture = Fixture::new().await;
    let s = v2_spec('b');
    let pod_policy = NativePoolPodPolicy::from(&fixture.client.config);
    let config_sha256 = model::digest(&fixture.client.config, &s).unwrap();
    let created = fixture
        .client
        .reconcile_pool_target_v2(&PoolReconcileSpec {
            config_sha256: config_sha256.clone(),
            spec: s,
            pod_policy,
            target_replicas: 1,
            fence: PoolFenceMetadata {
                op_id: "op-b".into(),
                op_fence: 1,
                release_seq: 1,
            },
        })
        .await
        .unwrap();

    let pools_path = format!("{}/sandboxwarmpools", prefix());
    let release_after_resync = Arc::new(Notify::new());
    {
        let mut state = fixture.state.lock().unwrap();
        // Script 1: BOOKMARK advances RV (0 re-LIST) then clean EOF -> reconnects with watch!
        state.watch.push_script(
            &pools_path,
            WatchScript::Events(vec![json!({
                "type": "BOOKMARK",
                "object": {
                    "apiVersion": super::API_VERSION,
                    "kind": "SandboxWarmPool",
                    "metadata": {"resourceVersion": "777"}
                }
            })]),
        );
        // Script 2: 410 Gone forces a single bounded resync LIST and increments restart counter.
        state.watch.push_script(
            &pools_path,
            WatchScript::Events(vec![json!({
                "type": "ERROR",
                "object": {
                    "apiVersion": "v1",
                    "kind": "Status",
                    "status": "Failure",
                    "reason": "Expired",
                    "message": "too old resource version",
                    "code": 410
                }
            })]),
        );
        // Script 3: Hold open after resync and push a MODIFIED readiness event.
        let mut ready_pool = state.rows[&format!("{pools_path}/{}", created.binding.name)].clone();
        ready_pool["metadata"]["resourceVersion"] = json!("888");
        ready_pool["status"] = json!({"observedGeneration": 1, "readyReplicas": 1});
        state.watch.push_script(
            &pools_path,
            WatchScript::HoldUntil {
                events: vec![json!({"type": "MODIFIED", "object": ready_pool})],
                release: release_after_resync.clone(),
            },
        );
    }

    let handle =
        PoolReflectorCache::spawn(fixture.kubernetes.clone(), fixture.client.config.clone());
    let cache = handle.cache();
    assert!(cache.wait_initial_sync(Duration::from_secs(2)).await);

    // Wait for MODIFIED event after BOOKMARK + 410 Gone recovery to flip ready_replicas == 1.
    tokio::time::timeout(Duration::from_secs(3), async {
        let changed = cache.changed();
        loop {
            let notified = changed.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if cache
                .get_pool(&config_sha256)
                .is_some_and(|v| v.status.ready_replicas == 1 && v.status.observed)
            {
                return;
            }
            notified.await;
        }
    })
    .await
    .expect("reflector should recover from 410 Gone and ingest MODIFIED readiness");

    let health = cache.health();
    assert!(health.initial_sync_complete);
    assert!(
        health.pool_watch_restarts >= 1,
        "410 Gone must increment pool_watch_restarts"
    );
    // Verify BOOKMARK RV ("777") was sent on the reconnect before 410 Gone!
    let watch_queries: Vec<String> = fixture
        .state
        .lock()
        .unwrap()
        .calls
        .iter()
        .filter(|(c, _)| c == &format!("WATCH {pools_path}"))
        .map(|(_, q)| q.as_str().unwrap_or_default().to_owned())
        .collect();
    assert!(
        watch_queries
            .iter()
            .any(|q| q.contains("resourceVersion=777")),
        "expected BOOKMARK RV=777 reconnect in {watch_queries:?}"
    );
    // Snapshot remained readable across disconnect/resync; exactly 2 LISTs (initial + 1 post-410).
    let list_count = fixture
        .state
        .lock()
        .unwrap()
        .calls
        .iter()
        .filter(|(c, _)| c == &format!("GET {pools_path}"))
        .count();
    assert_eq!(list_count, 2);
    assert_eq!(health.netpol_watch_restarts, 0);
    release_after_resync.notify_waiters();
    handle.shutdown();
}

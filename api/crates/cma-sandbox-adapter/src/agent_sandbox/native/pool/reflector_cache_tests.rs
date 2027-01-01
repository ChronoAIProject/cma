//! Tests for list-free pool reflection and retirement after provider objects are gone.
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use tokio::sync::Notify;

use super::fixture::{prefix, Fixture};
use super::fixture_watch::WatchScript;
use super::network_policy_tests::policy;
use super::tests::spec;
use super::v2_trace::{PoolWriteDecision, ProviderWrite};
use super::{
    isolation_profile_sha256, model, AgentSandboxPools, NativePoolBinding, NativePoolControlV2,
    NativePoolPodPolicy, NativePoolSpec, PoolFenceMetadata, PoolReconcileSpec, PoolReconcileTrace,
    PoolReflectorCache, PoolRemovalStatus,
};
use crate::HomeVolumeMode;

#[path = "cached_retirement_tests.rs"]
mod cached_retirement_tests;
#[path = "reconcile_create_tests.rs"]
mod reconcile_create_tests;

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
        cma_runtime_wire::runtime_bootstrap::RUNTIME_HOME_LAYOUT_LABEL.into(),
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
        .reconcile_pool_target_v2(
            &PoolReconcileSpec {
                config_sha256: config_sha256.clone(),
                spec: s.clone(),
                pod_policy: pod_policy.clone(),
                target_replicas: 2,
                fence: PoolFenceMetadata {
                    op_id: "op-init".into(),
                    op_fence: 3,
                    release_seq: 1,
                },
            },
            &mut PoolReconcileTrace::default(),
        )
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
        assert_eq!(v2_pools.inventory().await.unwrap(), inv);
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
async fn only_v2_templates_supply_current_bindings_but_all_identities_stay_visible() {
    use kube::ResourceExt;

    let mut fixture = Fixture::new().await;
    fixture.client.config.template_network_policy = Some(policy("10.254.0.0/16"));
    let config = &fixture.client.config;
    let mut raw = super::reflector_cache::RawWatchState::default();
    let mut inputs = Vec::new();
    for (tag, replicas) in [('a', 2), ('b', 2), ('c', 2), ('d', 0), ('e', 2), ('f', 2)] {
        let spec = v2_spec(tag);
        let mut template = if tag == 'b' {
            model::template(config, &spec).unwrap()
        } else {
            model::template_v2(config, &spec).unwrap()
        };
        template.metadata.uid = Some(format!("template-{tag}"));
        template.metadata.resource_version = Some("1".into());
        let mut pool = model::pool_with_fence(config, &spec, &template, replicas, 7).unwrap();
        pool.metadata.uid = Some(format!("pool-{tag}"));
        pool.metadata.resource_version = Some("1".into());
        pool.metadata.generation = Some(1);
        pool.data["status"] = json!({"observedGeneration": 1, "readyReplicas": replicas});
        if matches!(tag, 'c' | 'f') {
            template.data["spec"]["podTemplate"]["spec"]["containers"][0]["image"] =
                json!("drifted-image");
        }
        if matches!(tag, 'e' | 'f') {
            template.metadata.deletion_timestamp =
                Some(serde_json::from_value(json!("2026-12-03T00:00:01Z")).unwrap());
        }
        inputs.push((
            tag,
            model::digest(config, &spec).unwrap(),
            pool.name_any(),
            template.name_any(),
        ));
        raw.pools.insert(pool.name_any(), pool);
        raw.templates.insert(template.name_any(), template);
    }

    let projection = super::reflector_watch::build_projection(config, &raw);
    let cache = PoolReflectorCache::from_projection(projection);
    let projection = cache.snapshot();
    assert_eq!(projection.pools.len(), 3);
    for (tag, digest, pool, template) in inputs {
        assert!(projection.pool_names.contains(&pool));
        assert!(projection.template_names.contains(&template));
        match tag {
            'a' => assert!(projection.pools[&digest].status.has_ready_spare()),
            'd' => {
                assert_eq!(projection.pools[&digest].status.desired_replicas, 0);
                assert!(cache.select_cached_any(&digest).is_some());
            }
            'e' => {
                let view = cache.get_pool(&digest).unwrap();
                assert!(!view.deleting);
                assert!(view.template_deleting && view.status.observed);
                assert_eq!(
                    (view.status.desired_replicas, view.status.ready_replicas),
                    (2, 2)
                );
                assert_eq!(view.op_fence, Some(7));
                assert!(cache.select_cached(&digest).is_none());
                assert!(cache.select_cached_any(&digest).is_none());
                assert!(cache
                    .inventory_cached()
                    .iter()
                    .all(|row| row.binding.config_sha256 != digest));
            }
            _ => assert!(!projection.pools.contains_key(&digest), "{tag}"),
        }
    }
    let state = fixture.state.lock().unwrap();
    assert!(state.calls.is_empty());
    assert!(state.list_queries.is_empty());
}

#[tokio::test]
async fn reflector_handles_bookmark_410_gone_and_live_delta_events_without_dropping_snapshot() {
    let fixture = Fixture::new().await;
    let s = v2_spec('b');
    let pod_policy = NativePoolPodPolicy::from(&fixture.client.config);
    let config_sha256 = model::digest(&fixture.client.config, &s).unwrap();
    let created = fixture
        .client
        .reconcile_pool_target_v2(
            &PoolReconcileSpec {
                config_sha256: config_sha256.clone(),
                spec: s,
                pod_policy,
                target_replicas: 1,
                fence: PoolFenceMetadata {
                    op_id: "op-b".into(),
                    op_fence: 1,
                    release_seq: 1,
                },
            },
            &mut PoolReconcileTrace::default(),
        )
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

/// Reconcile one v2 pool through the fixture and return its digest and binding.
async fn reconciled_pool(fixture: &Fixture, tag: char) -> (String, NativePoolBinding) {
    let s = v2_spec(tag);
    let pod_policy = NativePoolPodPolicy::from(&fixture.client.config);
    let config_sha256 = model::digest(&fixture.client.config, &s).unwrap();
    let status = fixture
        .client
        .reconcile_pool_target_v2(
            &PoolReconcileSpec {
                config_sha256: config_sha256.clone(),
                spec: s,
                pod_policy,
                target_replicas: 1,
                fence: PoolFenceMetadata {
                    op_id: format!("op-{tag}"),
                    op_fence: 1,
                    release_seq: 1,
                },
            },
            &mut PoolReconcileTrace::default(),
        )
        .await
        .unwrap();
    (config_sha256, status.binding)
}

async fn retire(
    pools: &AgentSandboxPools,
    config_sha256: &str,
    binding: &NativePoolBinding,
) -> PoolRemovalStatus {
    pools
        .retire_pool_v2(
            config_sha256,
            Some(&binding.uid),
            Some(&binding.template_uid),
        )
        .await
        .unwrap()
}

/// The HTTP requests issued so far, without the reflector's long-lived WATCH connections.
fn http_calls(fixture: &Fixture) -> Vec<String> {
    fixture
        .state
        .lock()
        .unwrap()
        .calls
        .iter()
        .map(|(call, _)| call.clone())
        .filter(|call| !call.starts_with("WATCH "))
        .collect()
}

/// Queue one Watch event on `collection` and wait until the cache satisfies `seen`.
async fn deliver(
    fixture: &Fixture,
    cache: &PoolReflectorCache,
    collection: &str,
    event: serde_json::Value,
    seen: impl Fn(&PoolReflectorCache) -> bool,
) {
    fixture
        .state
        .lock()
        .unwrap()
        .watch
        .push_live_event(collection, event);
    tokio::time::timeout(Duration::from_secs(3), async {
        let changed = cache.changed();
        loop {
            let notified = changed.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if seen(cache) {
                return;
            }
            notified.await;
        }
    })
    .await
    .expect("the reflector publishes the Watch event");
}

/// A foreground retirement woken by each Watch delta deletes the cached pool
/// directly with 0 GETs and issues 1 GET before the template DELETE, with no LIST.
#[tokio::test]
async fn v2_retirement_uses_the_watch_cache_and_issues_one_get() {
    let fixture = Fixture::new().await;
    let (config_sha256, binding) = reconciled_pool(&fixture, 'c').await;
    let pools_path = format!("{}/sandboxwarmpools", prefix());
    let templates_path = format!("{}/sandboxtemplates", prefix());
    let pool_path = format!("{pools_path}/{}", model::pool_name(&config_sha256));
    let template_path = format!("{templates_path}/{}", model::template_name(&config_sha256));
    let pool_row = fixture.state.lock().unwrap().rows[&pool_path].clone();
    let template_row = fixture.state.lock().unwrap().rows[&template_path].clone();

    let handle =
        PoolReflectorCache::spawn(fixture.kubernetes.clone(), fixture.client.config.clone());
    let cache = Arc::new(handle.cache());
    assert!(cache.wait_initial_sync(Duration::from_secs(2)).await);
    let pools = fixture.client.clone().with_reflector_cache(cache.clone());
    fixture.state.lock().unwrap().calls.clear();
    fixture.state.lock().unwrap().list_queries.clear();

    // Pass 1: the cache holds the live pool UID/RV, so retirement deletes it directly (0 GETs).
    assert_eq!(
        retire(&pools, &config_sha256, &binding).await,
        PoolRemovalStatus::PendingPoolDeletion
    );
    // Foreground deletion keeps the pool, marked deleting, until its members are gone.
    let mut deleting_pool = pool_row;
    deleting_pool["metadata"]["deletionTimestamp"] = json!("2026-12-03T00:00:00Z");
    deleting_pool["status"] = json!({"observedGeneration": 1, "readyReplicas": 1});
    fixture
        .state
        .lock()
        .unwrap()
        .rows
        .insert(pool_path.clone(), deleting_pool.clone());
    let modified = json!({"type": "MODIFIED", "object": deleting_pool.clone()});
    deliver(&fixture, &cache, &pools_path, modified, |cache| {
        cache
            .get_pool(&config_sha256)
            .is_some_and(|view| view.deleting)
    })
    .await;
    let observation = pools.get_cached_pool(&config_sha256).unwrap();
    assert!(observation.deleting);
    assert!(observation.status.observed);
    assert_eq!(observation.status.desired_replicas, 1);
    assert_eq!(observation.status.ready_replicas, 1);
    assert_eq!(observation.op_fence, Some(1));
    assert!(pools.select_cached(&config_sha256).is_none());
    assert!(cache.select_cached_any(&config_sha256).is_none());
    assert!(pools.inventory_cached().unwrap().is_empty());

    // Pass 2: the cache already shows the deletion.
    assert_eq!(
        retire(&pools, &config_sha256, &binding).await,
        PoolRemovalStatus::PendingPoolDeletion
    );
    fixture.state.lock().unwrap().rows.remove(&pool_path);
    let deleted = json!({"type": "DELETED", "object": deleting_pool});
    deliver(&fixture, &cache, &pools_path, deleted, |cache| {
        cache.saw_pool_removed(&model::pool_name(&config_sha256), Some(&binding.uid))
    })
    .await;

    // Pass 3: the Watch saw the pool removed, so retirement reads the template once and
    // deletes it.
    assert_eq!(
        retire(&pools, &config_sha256, &binding).await,
        PoolRemovalStatus::PendingTemplateDeletion
    );
    let mut deleting_template = template_row;
    deleting_template["metadata"]["deletionTimestamp"] = json!("2026-12-03T00:00:01Z");
    fixture
        .state
        .lock()
        .unwrap()
        .rows
        .insert(template_path.clone(), deleting_template.clone());
    let modified = json!({"type": "MODIFIED", "object": deleting_template.clone()});
    let template_name = model::template_name(&config_sha256);
    deliver(&fixture, &cache, &templates_path, modified, |cache| {
        cache.is_template_deleting(&template_name, Some(&binding.template_uid))
    })
    .await;
    // Pass 4: the cached deletion witness holds only for the original template UID.
    assert_eq!(
        retire(&pools, &config_sha256, &binding).await,
        PoolRemovalStatus::PendingTemplateDeletion
    );
    let before_wrong_uid = http_calls(&fixture);
    assert_eq!(
        pools
            .retire_pool_v2(&config_sha256, Some(&binding.uid), Some("another-template-uid"))
            .await
            .unwrap_err(),
        crate::AdapterError::NativePoolBindingUidMismatch
    );
    assert_eq!(http_calls(&fixture), before_wrong_uid);
    fixture.state.lock().unwrap().rows.remove(&template_path);
    let deleted = json!({"type": "DELETED", "object": deleting_template});
    deliver(&fixture, &cache, &templates_path, deleted, |cache| {
        cache.saw_template_removed(&template_name, Some(&binding.template_uid))
    })
    .await;

    // Pass 5: both removals were observed, so finality needs no request.
    assert_eq!(
        retire(&pools, &config_sha256, &binding).await,
        PoolRemovalStatus::Removed
    );
    assert_eq!(
        http_calls(&fixture),
        [
            format!("DELETE {pool_path}"),
            format!("DELETE {template_path}"),
        ]
    );
    assert!(fixture.state.lock().unwrap().list_queries.is_empty());

    // An observed removal proves only the object the Watch saw: another UID asks the API.
    fixture.state.lock().unwrap().calls.clear();
    assert_eq!(
        pools
            .retire_pool_v2(
                &config_sha256,
                Some("another-pool-uid"),
                Some(&binding.template_uid),
            )
            .await
            .unwrap(),
        PoolRemovalStatus::Removed
    );
    assert_eq!(http_calls(&fixture), [format!("GET {pool_path}")]);

    // Without UIDs a remembered removal could belong to an earlier same-name object.
    fixture.state.lock().unwrap().calls.clear();
    assert_eq!(
        pools
            .retire_pool_v2(&config_sha256, None, None)
            .await
            .unwrap(),
        PoolRemovalStatus::Removed
    );
    assert_eq!(
        http_calls(&fixture),
        [format!("GET {pool_path}"), format!("GET {template_path}")]
    );

    // A new object with the same name prevents trusting the previous removal.
    fixture.state.lock().unwrap().calls.clear();
    let spec = v2_spec('c');
    let mut new_template = model::template_v2(&fixture.client.config, &spec).unwrap();
    new_template.metadata.uid = Some("replacement".into());
    new_template.metadata.resource_version = Some("900".into());
    let new_template = json!(new_template);
    fixture.state.lock().unwrap().rows.insert(template_path.clone(), new_template.clone());
    deliver(
        &fixture,
        &cache,
        &templates_path,
        json!({"type":"ADDED","object":new_template}),
        |cache| !cache.is_template_absent(&template_name),
    )
    .await;
    assert!(!cache.saw_template_removed(&template_name, Some(&binding.template_uid)));
    assert_eq!(
        pools
            .retire_pool_v2(&config_sha256, Some(&binding.uid), Some(&binding.template_uid))
            .await
            .unwrap_err(),
        crate::AdapterError::NativePoolBindingUidMismatch
    );
    assert!(http_calls(&fixture).is_empty());
    handle.shutdown();
}

/// A synced cache that never delivered a pool must not report it removed: absence there
/// means the Watch lags, so every retirement step still asks the API.
#[tokio::test]
async fn v2_retirement_never_trusts_absence_the_watch_did_not_observe() {
    let fixture = Fixture::new().await;
    let handle =
        PoolReflectorCache::spawn(fixture.kubernetes.clone(), fixture.client.config.clone());
    let cache = Arc::new(handle.cache());
    assert!(cache.wait_initial_sync(Duration::from_secs(2)).await);
    // Created after the initial LIST, with no Watch event: the cache never sees it.
    let (config_sha256, binding) = reconciled_pool(&fixture, 'd').await;
    let pool_path = format!(
        "{}/sandboxwarmpools/{}",
        prefix(),
        model::pool_name(&config_sha256)
    );
    let template_path = format!(
        "{}/sandboxtemplates/{}",
        prefix(),
        model::template_name(&config_sha256)
    );
    assert!(cache.is_pool_absent(&model::pool_name(&config_sha256)));
    assert!(cache.is_template_absent(&model::template_name(&config_sha256)));
    let pools = fixture.client.clone().with_reflector_cache(cache.clone());
    fixture.state.lock().unwrap().calls.clear();

    fixture.state.lock().unwrap().read_replies.push_back((
        pool_path.clone(),
        404,
        json!({"apiVersion":"v1", "kind":"Status", "status":"Failure",
            "reason":"Unknown", "message":"fixture generic 404", "code":404}),
    ));
    assert_eq!(
        pools
            .retire_pool_v2(&config_sha256, Some(&binding.uid), Some(&binding.template_uid))
            .await
            .unwrap_err(),
        crate::AdapterError::Unavailable("Kubernetes Sandbox operation failed".into())
    );
    assert_eq!(http_calls(&fixture), [format!("GET {pool_path}")]);
    fixture.state.lock().unwrap().calls.clear();

    let original = fixture.row("sandboxwarmpools", &binding.name);
    let foreign = crate::AdapterError::Rejected(
        "warm pool retirement refused: object not owned by this deployment".into(),
    );
    let definition = crate::AdapterError::Rejected(
        "warm pool retirement refused: definition kind or config digest does not match".into(),
    );
    let owner_path = format!("/metadata/labels/{}", super::OWNER_LABEL.replace('~', "~0").replace('/', "~1"));
    for (field, value, expected) in [
        ("/metadata/namespace", json!("foreign"), foreign.clone()),
        (owner_path.as_str(), json!("foreign-owner"), foreign),
        ("/metadata/uid", json!("replacement"), crate::AdapterError::NativePoolBindingUidMismatch),
        ("/kind", json!("OtherKind"), definition.clone()),
        ("/metadata/annotations/cma~1native-pool-config", json!("other-config"), definition),
    ] {
        fixture.edit("sandboxwarmpools", &binding.name, |row| {
            *row.pointer_mut(field).unwrap() = value;
        });
        assert_eq!(
            pools.retire_pool_v2(&config_sha256, Some(&binding.uid), Some(&binding.template_uid))
                .await
                .unwrap_err(),
            expected
        );
        assert_eq!(http_calls(&fixture), [format!("GET {pool_path}")]);
        fixture.state.lock().unwrap().calls.clear();
        fixture.edit("sandboxwarmpools", &binding.name, |row| *row = original.clone());
    }

    fixture.state.lock().unwrap().write_replies.push_back((
        format!("DELETE {pool_path}"),
        412,
        json!({"apiVersion":"v1", "kind":"Status", "status":"Failure",
            "reason":"PreconditionFailed", "message":"fixture stale version","code":412}),
    ));
    assert_eq!(
        pools.retire_pool_v2(&config_sha256, Some(&binding.uid), Some(&binding.template_uid))
            .await
            .unwrap_err(),
        crate::AdapterError::Unavailable(
            "Kubernetes precondition failed deleting SandboxWarmPool; retry".into()
        )
    );
    assert_eq!(
        http_calls(&fixture),
        [format!("GET {pool_path}"), format!("DELETE {pool_path}")]
    );
    fixture.state.lock().unwrap().calls.clear();

    assert_eq!(
        retire(&pools, &config_sha256, &binding).await,
        PoolRemovalStatus::PendingPoolDeletion
    );
    assert_eq!(
        retire(&pools, &config_sha256, &binding).await,
        PoolRemovalStatus::PendingTemplateDeletion
    );
    assert_eq!(
        retire(&pools, &config_sha256, &binding).await,
        PoolRemovalStatus::Removed
    );
    assert_eq!(
        http_calls(&fixture),
        [
            format!("GET {pool_path}"),
            format!("DELETE {pool_path}"),
            format!("GET {pool_path}"),
            format!("GET {template_path}"),
            format!("DELETE {template_path}"),
            format!("GET {pool_path}"),
            format!("GET {template_path}"),
        ]
    );
    let gone = {
        let state = fixture.state.lock().unwrap();
        !state.rows.contains_key(&pool_path) && !state.rows.contains_key(&template_path)
    };
    assert!(gone);
    handle.shutdown();
}

/// Draining an existing cached pool to zero and retiring it through Watch deltas
/// costs 1 GET total (0 GETs for drain PATCH, 0 GETs for Pool DELETE, 1 GET for Template DELETE)
/// while still refusing a stale lower fence before any write.
#[tokio::test]
async fn v2_drain_and_retire_uses_watch_cache_with_one_get_and_preserves_fencing() {
    let fixture = Fixture::new().await;
    let s = v2_spec('e');
    let pod_policy = NativePoolPodPolicy::from(&fixture.client.config);
    let config_sha256 = model::digest(&fixture.client.config, &s).unwrap();
    let created = fixture
        .client
        .reconcile_pool_target_v2(
            &PoolReconcileSpec {
                config_sha256: config_sha256.clone(),
                spec: s.clone(),
                pod_policy: pod_policy.clone(),
                target_replicas: 1,
                fence: PoolFenceMetadata {
                    op_id: "op-init-e".into(),
                    op_fence: 2,
                    release_seq: 1,
                },
            },
            &mut PoolReconcileTrace::default(),
        )
        .await
        .unwrap();
    let pools_path = format!("{}/sandboxwarmpools", prefix());
    let templates_path = format!("{}/sandboxtemplates", prefix());
    let pool_path = format!("{pools_path}/{}", model::pool_name(&config_sha256));
    let template_path = format!("{templates_path}/{}", model::template_name(&config_sha256));
    let template_row = fixture.state.lock().unwrap().rows[&template_path].clone();

    let handle =
        PoolReflectorCache::spawn(fixture.kubernetes.clone(), fixture.client.config.clone());
    let cache = Arc::new(handle.cache());
    assert!(cache.wait_initial_sync(Duration::from_secs(2)).await);
    let pools = fixture.client.clone().with_reflector_cache(cache.clone());
    fixture.state.lock().unwrap().calls.clear();
    fixture.state.lock().unwrap().list_queries.clear();

    // The unchanged target with an older cached fence needs one live GET and no PATCH.
    let mut unchanged_trace = PoolReconcileTrace::default();
    let unchanged = pools
        .reconcile_pool_target_v2(
            &PoolReconcileSpec {
                config_sha256: config_sha256.clone(),
                spec: s.clone(),
                pod_policy: pod_policy.clone(),
                target_replicas: 1,
                fence: PoolFenceMetadata {
                    op_id: "op-newer-noop".into(),
                    op_fence: 3,
                    release_seq: 2,
                },
            },
            &mut unchanged_trace,
        )
        .await
        .unwrap();
    assert_eq!(unchanged.binding, created.binding);
    assert!(unchanged_trace.writes_attempted.is_empty());
    assert_eq!(http_calls(&fixture), [format!("GET {pool_path}")]);
    fixture.state.lock().unwrap().calls.clear();

    // A stale lower fence during cached drain refuses with 0 HTTP calls.
    let mut stale_trace = PoolReconcileTrace::default();
    let stale_err = pools
        .reconcile_pool_target_v2(
            &PoolReconcileSpec {
                config_sha256: config_sha256.clone(),
                spec: s.clone(),
                pod_policy: pod_policy.clone(),
                target_replicas: 0,
                fence: PoolFenceMetadata {
                    op_id: "op-stale-e".into(),
                    op_fence: 1,
                    release_seq: 1,
                },
            },
            &mut stale_trace,
        )
        .await
        .unwrap_err();
    assert_eq!(stale_err, crate::AdapterError::NativePoolTargetSuperseded);
    assert!(stale_trace.writes_attempted.is_empty());
    assert!(http_calls(&fixture).is_empty());

    // Two cached PATCH precondition failures get exactly one intervening live read.
    let patch = format!("PATCH {pool_path}");
    for _ in 0..2 {
        fixture.state.lock().unwrap().write_replies.push_back((
            patch.clone(),
            412,
            json!({"apiVersion":"v1","kind":"Status","status":"Failure","reason":"PreconditionFailed","message":"fixture stale version","code":412}),
        ));
    }
    let mut conflict_trace = PoolReconcileTrace::default();
    let rejected = pools
        .reconcile_pool_target_v2(
            &PoolReconcileSpec {
                config_sha256: config_sha256.clone(),
                spec: s.clone(),
                pod_policy: pod_policy.clone(),
                target_replicas: 0,
                fence: PoolFenceMetadata {
                    op_id: "op-conflict-e".into(),
                    op_fence: 3,
                    release_seq: 2,
                },
            },
            &mut conflict_trace,
        )
        .await
        .unwrap_err();
    assert_eq!(
        rejected,
        crate::AdapterError::Unavailable(
            "Kubernetes precondition failed patching SandboxWarmPool; retry".into()
        )
    );
    assert_eq!(
        conflict_trace.writes_attempted,
        [super::ProviderWrite::PoolPatch, super::ProviderWrite::PoolPatch]
    );
    assert_eq!(http_calls(&fixture), [patch.clone(), format!("GET {pool_path}"), patch]);
    fixture.state.lock().unwrap().calls.clear();

    // Valid cached drain issues 0 GETs and 1 CAS-guarded PATCH.
    let drained = pools
        .reconcile_pool_target_v2(
            &PoolReconcileSpec {
                config_sha256: config_sha256.clone(),
                spec: s,
                pod_policy,
                target_replicas: 0,
                fence: PoolFenceMetadata {
                    op_id: "op-drain-e".into(),
                    op_fence: 3,
                    release_seq: 2,
                },
            },
            &mut PoolReconcileTrace::default(),
        )
        .await
        .unwrap();
    assert_eq!(drained.desired_replicas, 0);
    assert_eq!(drained.binding.uid, created.binding.uid);
    let drained_row = fixture.state.lock().unwrap().rows[&pool_path].clone();
    deliver(
        &fixture,
        &cache,
        &pools_path,
        json!({"type": "MODIFIED", "object": drained_row.clone()}),
        |cache| {
            cache
                .get_pool(&config_sha256)
                .is_some_and(|view| view.status.desired_replicas == 0 && view.op_fence == Some(3))
        },
    )
    .await;

    // Retire pool (0 GETs) then template (1 GET) via Watch deltas.
    assert_eq!(
        retire(&pools, &config_sha256, &drained.binding).await,
        PoolRemovalStatus::PendingPoolDeletion
    );
    deliver(
        &fixture,
        &cache,
        &pools_path,
        json!({"type": "DELETED", "object": drained_row}),
        |cache| {
            cache.saw_pool_removed(
                &model::pool_name(&config_sha256),
                Some(&drained.binding.uid),
            )
        },
    )
    .await;
    assert_eq!(
        retire(&pools, &config_sha256, &drained.binding).await,
        PoolRemovalStatus::PendingTemplateDeletion
    );
    deliver(
        &fixture,
        &cache,
        &templates_path,
        json!({"type": "DELETED", "object": template_row}),
        |cache| {
            cache.saw_template_removed(
                &model::template_name(&config_sha256),
                Some(&drained.binding.template_uid),
            )
        },
    )
    .await;
    assert_eq!(
        retire(&pools, &config_sha256, &drained.binding).await,
        PoolRemovalStatus::Removed
    );
    assert_eq!(
        http_calls(&fixture),
        [
            format!("PATCH {pool_path}"),
            format!("DELETE {pool_path}"),
            format!("DELETE {template_path}"),
        ]
    );
    assert!(fixture.state.lock().unwrap().list_queries.is_empty());
    handle.shutdown();
}

#[tokio::test]
async fn v2_reconcile_uses_synchronized_absence_and_validates_fence_before_io() {
    let fixture = Fixture::new().await;
    let handle =
        PoolReflectorCache::spawn(fixture.kubernetes.clone(), fixture.client.config.clone());
    let cache = Arc::new(handle.cache());
    assert!(cache.wait_initial_sync(Duration::from_secs(2)).await);
    let client = fixture.client.clone().with_reflector_cache(cache);
    let spec = v2_spec('a');
    let digest = model::digest(&fixture.client.config, &spec).unwrap();
    let mut req = PoolReconcileSpec {
        config_sha256: digest,
        spec,
        pod_policy: NativePoolPodPolicy::from(&fixture.client.config),
        target_replicas: 0,
        fence: PoolFenceMetadata {
            op_id: "é".repeat(65),
            op_fence: 1,
            release_seq: 0,
        },
    };
    fixture.state.lock().unwrap().calls.clear();
    let mut trace = PoolReconcileTrace::default();
    req.target_replicas = 1_001;
    assert!(matches!(
        client.reconcile_pool_target_v2(&req, &mut trace).await,
        Err(crate::AdapterError::Rejected(message)) if message == "native warm pool target exceeds its bound"
    ));
    assert!(http_calls(&fixture).is_empty());
    assert!(trace.writes_attempted.is_empty());
    req.target_replicas = 0;

    assert!(matches!(
        client.reconcile_pool_target_v2(&req, &mut trace).await,
        Err(crate::AdapterError::Rejected(message)) if message == "invalid warm pool v2 fence metadata"
    ));
    assert!(http_calls(&fixture).is_empty());
    assert!(trace.writes_attempted.is_empty());

    req.fence.op_id = "é".repeat(64);
    req.fence.op_fence = 0;
    assert!(matches!(
        client.reconcile_pool_target_v2(&req, &mut trace).await,
        Err(crate::AdapterError::Rejected(message)) if message == "invalid warm pool v2 fence metadata"
    ));
    assert!(http_calls(&fixture).is_empty());
    assert!(trace.writes_attempted.is_empty());

    req.fence.op_fence = 1;
    let created = client
        .reconcile_pool_target_v2(&req, &mut trace)
        .await
        .unwrap();
    assert_eq!(created.desired_replicas, 0);
    assert_eq!(
        trace.pool,
        Some(PoolWriteDecision::Written {
            pool_uid: Some(created.binding.uid)
        })
    );
    assert_eq!(
        trace.writes_attempted,
        [ProviderWrite::TemplateCreate, ProviderWrite::PoolCreate]
    );
    assert!(trace.creates_unanswered.is_empty());
    assert_eq!(
        http_calls(&fixture),
        [format!("POST {}/sandboxtemplates", prefix()), format!("POST {}/sandboxwarmpools", prefix())]
    );
    {
        let state = fixture.state.lock().unwrap();
        let pool_path = format!("POST {}/sandboxwarmpools", prefix());
        let (_, posted) = state
            .calls
            .iter()
            .find(|(call, _)| call == &pool_path)
            .unwrap();
        assert_eq!(posted["metadata"]["name"], created.binding.name);
        assert_eq!(
            posted["metadata"]["annotations"]["cma/native-pool-config"],
            req.config_sha256
        );
        assert_eq!(
            posted["metadata"]["annotations"]["cma/pool-template-uid"],
            created.binding.template_uid
        );
        assert_eq!(posted["metadata"]["annotations"]["cma/pool-op-fence"], "1");
        assert_eq!(posted["spec"]["replicas"], 0);
        assert_eq!(
            posted["spec"]["sandboxTemplateRef"]["name"],
            created.binding.template_name
        );
    }
    handle.shutdown();
}

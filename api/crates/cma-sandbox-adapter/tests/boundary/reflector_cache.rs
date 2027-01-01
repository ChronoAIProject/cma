use cma_sandbox_adapter::reflector_cache::{CachedPoolView, PoolProjection, PoolReflectorCache,
    ReflectorCounters, WatchKind};
use kube::api::DynamicObject;
use serde_json::json;

fn row(status: &str, deleting: bool, template_deleting: bool) -> CachedPoolView<&str> {
    CachedPoolView {
        status,
        deleting,
        template_deleting,
        pool_resource_version: "7".to_owned(),
        template_resource_version: "8".to_owned(),
        op_fence: Some(1),
        isolation_profile_sha256: None,
    }
}

#[tokio::test]
async fn reflector_cache_distinguishes_live_from_witnessed_absence() {
    let mut projection = PoolProjection::<_, ()>::default();
    projection
        .pools
        .insert("two".into(), row("b", false, false));
    projection
        .pools
        .insert("one".into(), row("a", false, false));
    projection
        .pools
        .insert("terminating".into(), row("p", true, false));
    projection
        .pools
        .insert("template-terminating".into(), row("t", false, true));
    projection
        .removed_pools
        .insert("original".into(), "pool-uid".into());
    projection
        .removed_templates
        .insert("gone".into(), "template-uid".into());
    projection
        .deleting_templates
        .insert("deleting".into(), "deleting-uid".into());
    projection.pool_names.insert("reappeared".into());
    projection
        .removed_pools
        .insert("reappeared".into(), "old-uid".into());
    let raw: DynamicObject = serde_json::from_value(json!({
        "apiVersion":"extensions.agents.x-k8s.io/v1beta1", "kind":"SandboxWarmPool",
        "metadata":{"name":"raw","uid":"raw-uid"},
    }))
    .unwrap();
    projection.raw_pools.insert("raw".into(), raw.clone());
    projection.pool_names.insert("raw".into());
    let unsynced = PoolReflectorCache::from_projection(projection.clone());
    assert!(!unsynced.is_pool_absent("absent"));
    assert!(unsynced.synced_pool("raw").is_none());
    assert!(!unsynced.wait_initial_sync(std::time::Duration::ZERO).await);
    projection.pools_synced = true;
    projection.templates_synced = true;
    assert!(!projection.is_synced());
    projection.netpols_synced = true;
    let cache = PoolReflectorCache::from_projection(projection);
    assert!(cache.health().initial_sync_complete);
    assert_eq!(cache.health().pool_watch_restarts, 0);
    assert!(cache.wait_initial_sync(std::time::Duration::ZERO).await);
    assert!(cache.is_pool_absent("absent"));
    assert!(cache.is_template_absent("absent"));
    assert!(!cache.is_pool_absent("raw"));
    assert_eq!(cache.synced_pool("raw"), Some(Some(raw)));
    assert_eq!(cache.synced_pool("absent"), Some(None));
    assert!(cache.saw_pool_removed("original", Some("pool-uid")));
    assert!(!cache.saw_pool_removed("original", None));
    assert!(!cache.saw_pool_removed("reappeared", Some("old-uid")));
    assert!(cache.saw_template_removed("gone", Some("template-uid")));
    assert!(!cache.saw_template_removed("gone", Some("new-template-uid")));
    assert!(cache.is_template_deleting("deleting", None));
    assert!(!cache.is_template_deleting("deleting", Some("wrong")));
    assert_eq!(cache.select("one", |status| Some(*status)), Some("a"));
    assert_eq!(
        cache.select("terminating", |_| -> Option<()> { panic!() }),
        None
    );
    assert_eq!(
        cache.select("template-terminating", |_| -> Option<()> { panic!() }),
        None
    );
    assert_eq!(cache.inventory_cached(|a, b| a.cmp(b)), ["a", "b"]);
}

#[test]
fn warm_pool_requires_all_observed_replica_evidence() {
    use cma_sandbox_adapter::reflector_cache_policy::reflector_cache_ready_spare;

    assert!(reflector_cache_ready_spare(true, 1, 1));
    assert!(!reflector_cache_ready_spare(false, 1, 1));
    assert!(!reflector_cache_ready_spare(true, 0, 1));
    assert!(!reflector_cache_ready_spare(true, 1, 0));
}

#[test]
fn reflector_sync_and_restart_routes_are_exact() {
    use std::sync::Arc;
    use tokio::sync::{watch, Notify};

    let pool: DynamicObject = serde_json::from_value(json!({
        "metadata":{"name":"pool","uid":"pool-uid"},
    }))
    .unwrap();
    let template: DynamicObject = serde_json::from_value(json!({
        "metadata":{"name":"template","uid":"template-uid"},
    }))
    .unwrap();
    let mut projection = PoolProjection::<(), ()>::default();
    projection.raw_pools.insert("pool".into(), pool.clone());
    projection
        .raw_templates
        .insert("template".into(), template.clone());
    let (sender, receiver) = watch::channel(Arc::new(projection.clone()));
    let counters = Arc::new(ReflectorCounters::default());
    let cache = PoolReflectorCache::new(receiver, Arc::new(Notify::new()), counters.clone());

    assert_eq!(cache.synced_pool("pool"), None);
    assert_eq!(cache.synced_pool("missing"), None);
    assert_eq!(cache.synced_template("template"), None);
    assert_eq!(cache.synced_template("missing"), None);
    projection.pools_synced = true;
    sender.send(Arc::new(projection.clone())).unwrap();
    assert_eq!(cache.synced_pool("pool"), Some(Some(pool)));
    assert_eq!(cache.synced_pool("missing"), Some(None));
    assert_eq!(cache.synced_template("template"), None);
    projection.pools_synced = false;
    projection.templates_synced = true;
    sender.send(Arc::new(projection)).unwrap();
    assert_eq!(cache.synced_pool("pool"), None);
    assert_eq!(cache.synced_template("template"), Some(Some(template)));
    assert_eq!(cache.synced_template("missing"), Some(None));

    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    metrics::with_local_recorder(&recorder, || {
        for (kind, label, count) in [
            (WatchKind::WarmPool, "sandboxwarmpool", 1),
            (WatchKind::Template, "sandboxtemplate", 2),
            (WatchKind::NetworkPolicy, "networkpolicy", 3),
        ] {
            assert_eq!(kind.metric_label(), label);
            for _ in 0..count {
                counters.record_restart(kind);
            }
        }
    });
    let health = cache.health();
    assert_eq!(health.pool_watch_restarts, 1);
    assert_eq!(health.template_watch_restarts, 2);
    assert_eq!(health.netpol_watch_restarts, 3);
    let report = recorder.handle().render();
    for (label, count) in [("sandboxwarmpool", 1), ("sandboxtemplate", 2), ("networkpolicy", 3)] {
        assert!(report.contains(&format!(
            "cma_warm_pool_watch_restarts_total{{kind=\"{label}\"}} {count}"
        )), "{report}");
    }
}

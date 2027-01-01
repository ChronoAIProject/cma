use super::{
    http_calls, model, prefix, v2_spec, Arc, Duration, Fixture, NativePoolControlV2,
    NativePoolPodPolicy, PoolFenceMetadata, PoolReconcileSpec, PoolReconcileTrace,
    PoolReflectorCache, PoolWriteDecision, ProviderWrite,
};

#[tokio::test]
async fn v2_reconcile_recovers_lost_create_replies_without_claiming_a_write() {
    let fixture = Fixture::new().await;
    let handle =
        PoolReflectorCache::spawn(fixture.kubernetes.clone(), fixture.client.config.clone());
    let cache = Arc::new(handle.cache());
    assert!(cache.wait_initial_sync(Duration::from_secs(2)).await);
    let client = fixture.client.clone().with_reflector_cache(cache);
    let spec = v2_spec('a');
    let config_sha256 = model::digest(&fixture.client.config, &spec).unwrap();
    let template_name = model::template_name(&config_sha256);
    let pool_name = model::pool_name(&config_sha256);
    let req = PoolReconcileSpec {
        config_sha256,
        spec,
        pod_policy: NativePoolPodPolicy::from(&fixture.client.config),
        target_replicas: 0,
        fence: PoolFenceMetadata {
            op_id: "recover-create".into(),
            op_fence: 3,
            release_seq: 0,
        },
    };
    fixture.state.lock().unwrap().calls.clear();
    fixture.lost("POST", "sandboxtemplates");
    fixture.lost("POST", "sandboxwarmpools");

    let mut trace = PoolReconcileTrace::default();
    let recovered = client
        .reconcile_pool_target_v2(&req, &mut trace)
        .await
        .unwrap();
    assert_eq!(
        (recovered.binding.name, recovered.binding.template_name),
        (pool_name.clone(), template_name.clone())
    );
    assert_eq!(recovered.desired_replicas, 0);
    assert_eq!(
        trace.pool,
        Some(PoolWriteDecision::Unchanged {
            pool_uid: Some(recovered.binding.uid)
        })
    );
    let attempted = [ProviderWrite::TemplateCreate, ProviderWrite::PoolCreate];
    assert_eq!(trace.writes_attempted, attempted);
    assert_eq!(trace.creates_unanswered, attempted);
    assert_eq!(
        http_calls(&fixture),
        [
            format!("POST {}/sandboxtemplates", prefix()),
            format!("GET {}/sandboxtemplates/{template_name}", prefix()),
            format!("POST {}/sandboxwarmpools", prefix()),
            format!("GET {}/sandboxwarmpools/{pool_name}", prefix()),
        ]
    );
    handle.shutdown();
}

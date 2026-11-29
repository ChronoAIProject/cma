use super::{
    fixture::{prefix, Fixture},
    home_tests::{adopted, assigned_spec, MEMBER, VOLUME},
    retirement::RETIRING,
    *,
};
use crate::{HomeVolumeAttachment, HomeVolumeMode};
use serde_json::json;

fn native_vct_spec() -> NativePoolSpec {
    let mut spec = tests::spec();
    spec.home.mode = HomeVolumeMode::NativeVctEmptyV1;
    spec.home.template_name.clear();
    spec.home.template_generation.clear();
    spec
}

fn binding(home: &HomeVolumeAttachment) -> &NativePoolBinding {
    &home
        .receipt
        .native_authority
        .as_ref()
        .unwrap()
        .claim
        .request
        .pool
}

fn spare_sandbox(pool: &NativePoolBinding, name: &str) -> serde_json::Value {
    let pool_hash = super::super::pods::name_hash(&pool.name);
    json!({
        "apiVersion": "agents.x-k8s.io/v1beta1",
        "kind": "Sandbox",
        "metadata": {
            "name": name,
            "namespace": "cma-test",
            "uid": format!("{name}-uid"),
            "resourceVersion": "210",
            "labels": {
                "agents.x-k8s.io/warm-pool-sandbox": pool_hash,
                "cma/pool-config": &pool.config_sha256[..52],
            },
            "ownerReferences": [{
                "apiVersion": API_VERSION,
                "kind": "SandboxWarmPool",
                "name": pool.name,
                "uid": pool.uid,
                "controller": true,
            }],
        }
    })
}

fn no_writes(fixture: &Fixture) {
    assert!(fixture
        .state
        .lock()
        .unwrap()
        .calls
        .iter()
        .all(|(call, _)| call.starts_with("GET ")));
}

#[tokio::test]
async fn zero_claims_retiring_pool_scales_to_zero_and_retires_definitions_on_stock_controller() {
    let fixture = Fixture::new().await;
    let pool = fixture
        .client
        .configure(&native_vct_spec(), 2)
        .await
        .unwrap()
        .binding;
    fixture.client.begin_retirement(&pool).await.unwrap();
    // Simulate a pool already annotated by an older AM binary while replicas > 0.
    fixture.edit("sandboxwarmpools", &pool.name, |row| {
        row["metadata"]["annotations"]["cma/native-pool-spare-drain-v1"] = json!(pool.uid);
        row["status"] = json!({
            "observedGeneration": row["metadata"]["generation"],
            "readyReplicas": 2,
        });
    });
    let spare_name = format!("{}-spare-0", pool.name);
    let spare_path =
        format!("/apis/agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxes/{spare_name}");
    fixture
        .state
        .lock()
        .unwrap()
        .rows
        .insert(spare_path.clone(), spare_sandbox(&pool, &spare_name));
    fixture.state.lock().unwrap().calls.clear();

    assert_eq!(
        fixture
            .client
            .retire_pool_outcome(&pool, &[])
            .await
            .unwrap(),
        NativePoolRetirement::PendingDrain
    );
    // First drain call patches spec.replicas = 0 with UID + resourceVersion CAS
    // and awaits controller observation of the new generation.
    assert_eq!(
        fixture
            .client
            .request_spare_drain(&pool, &[], &[])
            .await
            .unwrap(),
        NativePoolDrainStatus::Pending
    );
    let patched = fixture.row("sandboxwarmpools", &pool.name);
    assert_eq!(patched["spec"]["replicas"], 0);
    assert_eq!(
        patched["metadata"]["annotations"]["cma/native-pool-spare-drain-v1"],
        pool.uid
    );
    assert_eq!(patched["metadata"]["annotations"][RETIRING], "true");

    // Simulate stock agent-sandbox-controller scaling down the spare and observing generation.
    fixture.state.lock().unwrap().rows.remove(&spare_path);
    fixture.edit("sandboxwarmpools", &pool.name, |row| {
        row["status"] = json!({
            "observedGeneration": row["metadata"]["generation"],
            "readyReplicas": 0,
        });
    });
    assert_eq!(
        fixture
            .client
            .request_spare_drain(&pool, &[], &[])
            .await
            .unwrap(),
        NativePoolDrainStatus::Confirmed
    );
    assert_eq!(
        fixture
            .client
            .retire_pool_outcome(&pool, &[])
            .await
            .unwrap(),
        NativePoolRetirement::Removed
    );
    let state = fixture.state.lock().unwrap();
    assert!(!state
        .rows
        .contains_key(&format!("{}/sandboxwarmpools/{}", prefix(), pool.name)));
    assert!(!state.rows.contains_key(&format!(
        "{}/sandboxtemplates/{}",
        prefix(),
        pool.template_name
    )));
}

#[tokio::test]
async fn retained_detached_claim_allows_spare_downscale_while_preserving_claim_graph() {
    let fixture = Fixture::new().await;
    let claim = assigned_spec(&fixture, &native_vct_spec()).await;
    let home = adopted(&fixture, &claim).await;
    let pool = binding(&home).clone();
    fixture.client.begin_retirement(&pool).await.unwrap();
    fixture.edit("sandboxwarmpools", &pool.name, |row| {
        row["spec"]["replicas"] = json!(2);
    });
    let spare_name = format!("{}-spare-1", pool.name);
    let spare_path =
        format!("/apis/agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxes/{spare_name}");
    let retained_pod_path = "/api/v1/namespaces/cma-test/pods/retained-pod";
    let retained_pod = json!({
        "apiVersion": "v1",
        "kind": "Pod",
        "metadata": {
            "name": "retained-pod",
            "namespace": "cma-test",
            "uid": "retained-pod-uid",
            "resourceVersion": "210",
            "ownerReferences": [{
                "apiVersion": "agents.x-k8s.io/v1beta1",
                "kind": "Sandbox",
                "name": "warm-member",
                "uid": "member-uid",
                "controller": true,
            }],
        }
    });
    {
        let mut state = fixture.state.lock().unwrap();
        state
            .rows
            .insert(spare_path.clone(), spare_sandbox(&pool, &spare_name));
        state
            .rows
            .insert(retained_pod_path.into(), retained_pod.clone());
    }
    let claim_path = format!("{}/sandboxclaims/{}", prefix(), claim.name);
    let before_claim = fixture.state.lock().unwrap().rows[&claim_path].clone();
    let before_member = fixture.state.lock().unwrap().rows[MEMBER].clone();
    let before_volume = fixture.state.lock().unwrap().rows[VOLUME].clone();

    assert_eq!(
        fixture
            .client
            .request_spare_drain(&pool, std::slice::from_ref(&home), &[])
            .await
            .unwrap(),
        NativePoolDrainStatus::Pending
    );
    assert_eq!(
        fixture.row("sandboxwarmpools", &pool.name)["spec"]["replicas"],
        0
    );
    // Retained Claim, Sandbox, Pod and PVC are untouched.
    {
        let state = fixture.state.lock().unwrap();
        assert_eq!(state.rows[&claim_path], before_claim);
        assert_eq!(state.rows[MEMBER], before_member);
        assert_eq!(state.rows[VOLUME], before_volume);
        assert_eq!(state.rows[retained_pod_path], retained_pod);
    }
}

#[tokio::test]
async fn undetached_retained_sandbox_or_claimed_spare_fails_closed_without_downscaling() {
    for case in ["pool_label", "claim_owned_spare", "home_annotated_spare"] {
        let fixture = Fixture::new().await;
        let claim = assigned_spec(&fixture, &native_vct_spec()).await;
        let home = adopted(&fixture, &claim).await;
        let pool = binding(&home).clone();
        fixture.client.begin_retirement(&pool).await.unwrap();
        fixture.edit("sandboxwarmpools", &pool.name, |row| {
            row["spec"]["replicas"] = json!(2);
        });
        let pool_hash = super::super::pods::name_hash(&pool.name);
        {
            let mut state = fixture.state.lock().unwrap();
            match case {
                "pool_label" => {
                    state.rows.get_mut(MEMBER).unwrap()["metadata"]["labels"] =
                        json!({"agents.x-k8s.io/warm-pool-sandbox": pool_hash});
                }
                "claim_owned_spare" => {
                    let spare_name = format!("{}-spare-bad", pool.name);
                    let mut spare = spare_sandbox(&pool, &spare_name);
                    spare["metadata"]["ownerReferences"] = json!([{
                        "apiVersion": API_VERSION,
                        "kind": "SandboxClaim",
                        "name": "other-claim",
                        "uid": "other-claim-uid",
                        "controller": true,
                    }]);
                    state.rows.insert(
                        format!("/apis/agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxes/{spare_name}"),
                        spare,
                    );
                }
                _ => {
                    let spare_name = format!("{}-spare-home", pool.name);
                    let mut spare = spare_sandbox(&pool, &spare_name);
                    spare["metadata"]["annotations"] = json!({NATIVE_HOME_ANNOTATION: "recorded"});
                    state.rows.insert(
                        format!("/apis/agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxes/{spare_name}"),
                        spare,
                    );
                }
            }
            state.calls.clear();
        }
        assert!(
            fixture
                .client
                .request_spare_drain(&pool, std::slice::from_ref(&home), &[])
                .await
                .is_err(),
            "{case}"
        );
        no_writes(&fixture);
        assert_eq!(
            fixture.row("sandboxwarmpools", &pool.name)["spec"]["replicas"],
            2,
            "{case}"
        );
    }
}

#[tokio::test]
async fn zero_replica_drain_still_requires_observed_zero_ready_replicas() {
    let fixture = Fixture::new().await;
    let pool = fixture
        .client
        .configure(&native_vct_spec(), 0)
        .await
        .unwrap()
        .binding;
    fixture.client.begin_retirement(&pool).await.unwrap();
    fixture.edit("sandboxwarmpools", &pool.name, |row| {
        row["metadata"]["generation"] = json!(4);
        row["status"] = json!({"observedGeneration": 3, "readyReplicas": 0});
    });
    fixture.state.lock().unwrap().calls.clear();
    assert_eq!(
        fixture
            .client
            .request_spare_drain(&pool, &[], &[])
            .await
            .unwrap(),
        NativePoolDrainStatus::Pending
    );
    no_writes(&fixture);

    fixture.edit("sandboxwarmpools", &pool.name, |row| {
        row["status"] = json!({"observedGeneration": 4, "readyReplicas": 1});
    });
    assert_eq!(
        fixture
            .client
            .request_spare_drain(&pool, &[], &[])
            .await
            .unwrap(),
        NativePoolDrainStatus::Pending
    );

    fixture.edit("sandboxwarmpools", &pool.name, |row| {
        row["status"] = json!({"observedGeneration": 4, "readyReplicas": 0});
    });
    assert_eq!(
        fixture
            .client
            .request_spare_drain(&pool, &[], &[])
            .await
            .unwrap(),
        NativePoolDrainStatus::Confirmed
    );
}

#[tokio::test]
async fn pending_foreground_gc_returns_pending_deletion_instead_of_pending_drain() {
    for kind in ["sandboxwarmpools", "sandboxtemplates"] {
        let fixture = Fixture::new().await;
        let pool = fixture
            .client
            .configure(&native_vct_spec(), 0)
            .await
            .unwrap()
            .binding;
        fixture.client.begin_retirement(&pool).await.unwrap();
        if kind == "sandboxtemplates" {
            fixture.state.lock().unwrap().rows.remove(&format!(
                "{}/sandboxwarmpools/{}",
                prefix(),
                pool.name
            ));
        }
        let name = if kind == "sandboxwarmpools" {
            &pool.name
        } else {
            &pool.template_name
        };
        fixture.edit(kind, name, |row| {
            row["metadata"]["deletionTimestamp"] = json!("2026-11-28T00:00:00Z");
        });
        assert_eq!(
            fixture
                .client
                .retire_pool_outcome(&pool, &[])
                .await
                .unwrap(),
            NativePoolRetirement::PendingDeletion,
            "{kind}"
        );
    }
}

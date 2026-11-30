use super::{
    fixture::{prefix, Fixture},
    *,
};
use crate::HomeVolumeMode;
use serde_json::json;

fn native_vct_spec() -> NativePoolSpec {
    let mut spec = tests::spec();
    spec.home.mode = HomeVolumeMode::NativeVctEmptyV1;
    spec.home.template_name.clear();
    spec.home.template_generation.clear();
    spec
}

fn spare_sandbox(
    pool: &NativePoolBinding,
    name: &str,
    rv: &str,
    orphaned: bool,
) -> serde_json::Value {
    let pool_hash = super::super::pods::name_hash(&pool.name);
    let mut metadata = json!({
        "name": name,
        "namespace": "cma-test",
        "uid": format!("{name}-uid"),
        "resourceVersion": rv,
        "labels": {
            "agents.x-k8s.io/warm-pool-sandbox": pool_hash,
            "cma/pool-config": &pool.config_sha256[..52],
        },
    });
    if !orphaned {
        metadata["ownerReferences"] = json!([{
            "apiVersion": API_VERSION,
            "kind": "SandboxWarmPool",
            "name": pool.name,
            "uid": pool.uid,
            "controller": true,
        }]);
    }
    json!({
        "apiVersion": "agents.x-k8s.io/v1beta1",
        "kind": "Sandbox",
        "metadata": metadata,
    })
}

#[tokio::test]
async fn spare_delete_conflict_or_precondition_failed_fails_closed_without_settling() {
    for code in [409_u16, 412] {
        let fixture = Fixture::new().await;
        let pool = fixture
            .client
            .configure(&native_vct_spec(), 2)
            .await
            .unwrap()
            .binding;
        fixture.client.begin_retirement(&pool).await.unwrap();
        let spare_name = format!("{}-spare-adopted", pool.name);
        let spare_path =
            format!("/apis/agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxes/{spare_name}");
        {
            let mut state = fixture.state.lock().unwrap();
            // Simulate SandboxWarmPool already orphan-deleted while a spare is concurrently adopted.
            state
                .rows
                .remove(&format!("{}/sandboxwarmpools/{}", prefix(), pool.name));
            state.rows.insert(
                spare_path.clone(),
                spare_sandbox(&pool, &spare_name, "310", true),
            );
            if code == 409 {
                state.conflict.push(format!("DELETE {spare_path}"));
            } else {
                state
                    .precondition_failed
                    .push(format!("DELETE {spare_path}"));
            }
            state.calls.clear();
        }
        let error = fixture
            .client
            .request_spare_drain(&pool, &[], &[])
            .await
            .unwrap_err();
        assert!(
            matches!(error, crate::AdapterError::Rejected(_)),
            "code={code} expected Rejected, got {error:?}"
        );
        // The spare survived and SandboxTemplate was NOT removed.
        {
            let state = fixture.state.lock().unwrap();
            assert!(state.rows.contains_key(&spare_path), "code={code}");
            assert!(state.rows.contains_key(&format!(
                "{}/sandboxtemplates/{}",
                prefix(),
                pool.template_name
            )));
            let deletes: Vec<_> = state
                .calls
                .iter()
                .filter(|(call, _)| call.starts_with("DELETE "))
                .collect();
            assert_eq!(deletes.len(), 1, "code={code}");
            assert_eq!(deletes[0].0, format!("DELETE {spare_path}"));
            assert_eq!(deletes[0].1["propagationPolicy"], "Foreground");
            assert_eq!(
                deletes[0].1["preconditions"]["uid"],
                format!("{spare_name}-uid")
            );
            assert_eq!(deletes[0].1["preconditions"]["resourceVersion"], "310");
        }
        assert_eq!(
            fixture
                .client
                .retire_pool_outcome(&pool, &[])
                .await
                .unwrap(),
            NativePoolRetirement::PendingDrain,
            "code={code}"
        );
    }
}

#[tokio::test]
async fn crash_recovery_after_orphan_pool_delete_deletes_orphaned_spares_before_settling() {
    let fixture = Fixture::new().await;
    let pool = fixture
        .client
        .configure(&native_vct_spec(), 2)
        .await
        .unwrap()
        .binding;
    fixture.client.begin_retirement(&pool).await.unwrap();
    let pool_path = format!("{}/sandboxwarmpools/{}", prefix(), pool.name);
    let template_path = format!("{}/sandboxtemplates/{}", prefix(), pool.template_name);
    let spare_live = format!("{}-spare-live", pool.name);
    let spare_terminating = format!("{}-spare-term", pool.name);
    let spare_live_path =
        format!("/apis/agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxes/{spare_live}");
    let spare_term_path =
        format!("/apis/agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxes/{spare_terminating}");
    let spare_pod_path = "/api/v1/namespaces/cma-test/pods/spare-pod";
    {
        let mut state = fixture.state.lock().unwrap();
        // Simulate crash right after Orphan-deleting the pool and K8s GC stripping ownerRefs.
        state.rows.remove(&pool_path);
        state.rows.insert(
            spare_live_path.clone(),
            spare_sandbox(&pool, &spare_live, "501", true),
        );
        let mut terminating = spare_sandbox(&pool, &spare_terminating, "502", true);
        terminating["metadata"]["deletionTimestamp"] = json!("2026-11-29T00:00:00Z");
        state.rows.insert(spare_term_path.clone(), terminating);
        state.rows.insert(
            spare_pod_path.into(),
            json!({
                "apiVersion": "v1",
                "kind": "Pod",
                "metadata": {
                    "name": "spare-pod",
                    "namespace": "cma-test",
                    "uid": "spare-pod-uid",
                    "resourceVersion": "503",
                    "ownerReferences": [{
                        "apiVersion": "agents.x-k8s.io/v1beta1",
                        "kind": "Sandbox",
                        "name": spare_live,
                        "uid": format!("{spare_live}-uid"),
                        "controller": true,
                    }],
                }
            }),
        );
        state.calls.clear();
    }

    // Retry finds orphaned spares; deletes only the non-deleting spare with its fresh RV.
    assert_eq!(
        fixture
            .client
            .retire_pool_outcome(&pool, &[])
            .await
            .unwrap(),
        NativePoolRetirement::PendingDrain
    );
    assert_eq!(
        fixture
            .client
            .request_spare_drain(&pool, &[], &[])
            .await
            .unwrap(),
        NativePoolDrainStatus::Pending
    );
    {
        let state = fixture.state.lock().unwrap();
        assert!(!state.rows.contains_key(&spare_live_path));
        assert!(state.rows.contains_key(&spare_term_path));
        assert!(state.rows.contains_key(&template_path));
        let deletes: Vec<_> = state
            .calls
            .iter()
            .filter(|(call, _)| call.starts_with("DELETE "))
            .collect();
        assert_eq!(deletes.len(), 1);
        assert_eq!(deletes[0].0, format!("DELETE {spare_live_path}"));
        assert_eq!(deletes[0].1["propagationPolicy"], "Foreground");
        assert_eq!(
            deletes[0].1["preconditions"]["uid"],
            format!("{spare_live}-uid")
        );
        assert_eq!(deletes[0].1["preconditions"]["resourceVersion"], "501");
    }

    // While the terminating spare or orphan spare Pod still exists, stay Pending without writes.
    fixture.state.lock().unwrap().calls.clear();
    assert_eq!(
        fixture
            .client
            .request_spare_drain(&pool, &[], &[])
            .await
            .unwrap(),
        NativePoolDrainStatus::Pending
    );
    assert!(fixture
        .state
        .lock()
        .unwrap()
        .calls
        .iter()
        .all(|(call, _)| call.starts_with("GET ")));

    fixture.state.lock().unwrap().rows.remove(&spare_term_path);
    assert_eq!(
        fixture
            .client
            .request_spare_drain(&pool, &[], &[])
            .await
            .unwrap(),
        NativePoolDrainStatus::Pending,
        "orphan spare Pod must keep drain pending"
    );
    assert_eq!(
        fixture
            .client
            .retire_pool_outcome(&pool, &[])
            .await
            .unwrap(),
        NativePoolRetirement::PendingDrain
    );

    // Once the orphan spare Pod disappears, retire_pool_outcome deletes SandboxTemplate and settles.
    fixture.state.lock().unwrap().rows.remove(spare_pod_path);
    assert_eq!(
        fixture
            .client
            .retire_pool_outcome(&pool, &[])
            .await
            .unwrap(),
        NativePoolRetirement::Removed
    );
    assert!(!fixture
        .state
        .lock()
        .unwrap()
        .rows
        .contains_key(&template_path));
}

#[tokio::test]
async fn deleting_positive_pool_waits_before_deleting_spares() {
    let fixture = Fixture::new().await;
    let pool = fixture
        .client
        .configure(&native_vct_spec(), 2)
        .await
        .unwrap()
        .binding;
    fixture.client.begin_retirement(&pool).await.unwrap();
    fixture.edit("sandboxwarmpools", &pool.name, |row| {
        row["metadata"]["deletionTimestamp"] = json!("2026-11-29T00:00:00Z");
    });
    let spare_name = format!("{}-spare-0", pool.name);
    let spare_path =
        format!("/apis/agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxes/{spare_name}");
    {
        let mut state = fixture.state.lock().unwrap();
        state.rows.insert(
            spare_path.clone(),
            spare_sandbox(&pool, &spare_name, "400", false),
        );
        state.calls.clear();
    }
    assert_eq!(
        fixture
            .client
            .retire_pool_outcome(&pool, &[])
            .await
            .unwrap(),
        NativePoolRetirement::PendingDeletion
    );
    assert_eq!(
        fixture
            .client
            .request_spare_drain(&pool, &[], &[])
            .await
            .unwrap(),
        NativePoolDrainStatus::Pending
    );
    let state = fixture.state.lock().unwrap();
    assert!(state.rows.contains_key(&spare_path));
    assert!(state.calls.iter().all(|(call, _)| call.starts_with("GET ")));
}

#[tokio::test]
async fn spare_delete_concurrent_rv_bump_rejects_and_404_stays_pending() {
    for concurrent_adoption in [true, false] {
        let fixture = Fixture::new().await;
        let pool = fixture
            .client
            .configure(&native_vct_spec(), 2)
            .await
            .unwrap()
            .binding;
        fixture.client.begin_retirement(&pool).await.unwrap();
        let pool_path = format!("{}/sandboxwarmpools/{}", prefix(), pool.name);
        let spare_name = format!("{}-spare-race", pool.name);
        let spare_path =
            format!("/apis/agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxes/{spare_name}");
        {
            let mut state = fixture.state.lock().unwrap();
            state.rows.remove(&pool_path);
            state.rows.insert(
                spare_path.clone(),
                spare_sandbox(&pool, &spare_name, "600", true),
            );
            state.calls.clear();
        }
        // Pause the final pool-absence recheck (after drain_inventory lists sandboxes)
        // right before DELETE is issued.
        let gate = fixture.gate(
            format!("GET {pool_path}"),
            Some("GET /apis/agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxes".into()),
        );
        let pools = fixture.client.clone();
        let binding = pool.clone();
        let task = tokio::spawn(async move { pools.request_spare_drain(&binding, &[], &[]).await });
        gate.entered.notified().await;
        {
            let mut state = fixture.state.lock().unwrap();
            if concurrent_adoption {
                let row = state.rows.get_mut(&spare_path).unwrap();
                row["metadata"]["resourceVersion"] = json!("601");
                row["metadata"]["labels"]
                    .as_object_mut()
                    .unwrap()
                    .remove("agents.x-k8s.io/warm-pool-sandbox");
            } else {
                state.rows.remove(&spare_path);
            }
        }
        gate.release.notify_one();
        let outcome = task.await.unwrap();
        if concurrent_adoption {
            assert!(
                matches!(outcome, Err(crate::AdapterError::Rejected(_))),
                "concurrent adoption must fail closed: {outcome:?}"
            );
            assert!(fixture.state.lock().unwrap().rows.contains_key(&spare_path));
        } else {
            assert_eq!(outcome.unwrap(), NativePoolDrainStatus::Pending);
        }
    }
}

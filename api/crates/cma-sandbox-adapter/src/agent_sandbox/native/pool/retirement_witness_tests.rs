use super::fixture::{prefix, Fixture};
use super::home_tests::{adopted, assigned_spec, MEMBER, VOLUME};
use super::{
    model, AgentSandboxPools, NativePoolBinding, NativePoolControlV2, NativePoolPodPolicy,
    PoolFenceMetadata, PoolReconcileSpec, PoolReconcileTrace, PoolRemovalStatus,
};
use crate::{AdapterError, Result};
use serde_json::json;

fn endpoint(kind: &str, name: &str) -> String {
    format!("{}/{kind}/{name}", prefix())
}

fn definitions(binding: &NativePoolBinding) -> (String, String) {
    (
        endpoint("sandboxwarmpools", &binding.name),
        endpoint("sandboxtemplates", &binding.template_name),
    )
}

async fn configured_for_retirement(fixture: &Fixture) -> NativePoolBinding {
    let mut spec = super::selection_read_tests::spec();
    spec.home.mode = crate::HomeVolumeMode::NativeVctFullHomeV2;
    spec.image.labels.insert(
        cma_runtime_wire::runtime_bootstrap::RUNTIME_HOME_LAYOUT_LABEL.into(),
        "2".into(),
    );
    let config_sha256 = model::digest(&fixture.client.config, &spec).unwrap();
    let pod_policy = NativePoolPodPolicy::from(&fixture.client.config);
    let requested = PoolReconcileSpec {
        config_sha256,
        spec,
        pod_policy,
        target_replicas: 0,
        fence: PoolFenceMetadata {
            op_id: "op-retire-witness".into(),
            op_fence: 1,
            release_seq: 1,
        },
    };
    fixture
        .client
        .reconcile_pool_target_v2(&requested, &mut PoolReconcileTrace::default())
        .await
        .unwrap()
        .binding
}

fn fresh_client(fixture: &Fixture) -> AgentSandboxPools {
    AgentSandboxPools::new(fixture.kubernetes.clone(), fixture.client.config.clone())
}

async fn retire(
    client: &AgentSandboxPools,
    binding: &NativePoolBinding,
) -> Result<PoolRemovalStatus> {
    client
        .retire_pool_v2(
            &binding.config_sha256,
            Some(&binding.uid),
            Some(&binding.template_uid),
        )
        .await
}

#[tokio::test]
async fn retirement_refuses_replaced_definition_uid_before_definition_drift() {
    for pool_present in [true, false] {
        let fixture = Fixture::new().await;
        let binding = configured_for_retirement(&fixture).await;
        let (pool, template) = definitions(&binding);
        let before = {
            let mut state = fixture.state.lock().unwrap();
            let definition = if pool_present {
                state.rows.get_mut(&pool).unwrap()
            } else {
                state.rows.remove(&pool).unwrap();
                state.rows.get_mut(&template).unwrap()
            };
            definition["metadata"]["uid"] = json!("replacement");
            definition["spec"] = json!({});
            state.calls.clear();
            state.rows.clone()
        };
        assert_eq!(
            retire(&fresh_client(&fixture), &binding).await.unwrap_err(),
            AdapterError::NativePoolBindingUidMismatch,
            "pool_present={pool_present}"
        );
        let state = fixture.state.lock().unwrap();
        assert_eq!(state.rows, before);
        assert!(state.calls.iter().all(|(call, _)| call.starts_with("GET ")));
    }
}

#[tokio::test]
async fn retirement_refuses_missing_definition_ownership_on_the_original_uid() {
    for pool_present in [true, false] {
        for pointer in [
            "/metadata/resourceVersion",
            "/metadata/namespace",
            "/metadata/labels/cma~1control-plane",
            "/metadata/annotations/cma~1native-pool-config",
            "/kind",
        ] {
            let fixture = Fixture::new().await;
            let binding = configured_for_retirement(&fixture).await;
            let (pool, template) = definitions(&binding);
            let before = {
                let mut state = fixture.state.lock().unwrap();
                let definition = if pool_present {
                    state.rows.get_mut(&pool).unwrap()
                } else {
                    state.rows.remove(&pool).unwrap();
                    state.rows.get_mut(&template).unwrap()
                };
                *definition
                    .pointer_mut(pointer)
                    .unwrap_or_else(|| panic!("missing {pointer}")) = json!("");
                state.calls.clear();
                state.rows.clone()
            };
            assert!(
                matches!(
                    retire(&fresh_client(&fixture), &binding).await,
                    Err(AdapterError::Rejected(_))
                ),
                "pool_present={pool_present}, {pointer}"
            );
            let state = fixture.state.lock().unwrap();
            assert_eq!(state.rows, before);
            assert!(state.calls.iter().all(|(call, _)| call.starts_with("GET ")));
        }
    }
}

#[tokio::test]
async fn retirement_restarts_after_both_lost_delete_replies_and_preserves_other_rows() {
    let fixture = Fixture::new().await;
    let binding = configured_for_retirement(&fixture).await;
    // Leave a second owned pool and template beside the pair being retired.
    let mut other = super::tests::spec();
    other.cpu_millis += 250;
    fixture.client.configure(&other, 0).await.unwrap();
    super::home_tests::assigned(&fixture).await;

    let (pool, template) = definitions(&binding);
    let deletes = [format!("DELETE {pool}"), format!("DELETE {template}")];
    let mut expected = {
        let mut state = fixture.state.lock().unwrap();
        state.calls.clear();
        state.lose.extend(deletes.clone());
        state.rows.clone()
    };
    expected.remove(&pool).unwrap();
    expected.remove(&template).unwrap();

    assert!(retire(&fixture.client, &binding).await.is_err());
    {
        let state = fixture.state.lock().unwrap();
        assert!(!state.rows.contains_key(&pool));
        assert!(state.rows.contains_key(&template));
    }
    assert!(retire(&fresh_client(&fixture), &binding).await.is_err());
    let restarted = fresh_client(&fixture);
    for _ in 0..2 {
        assert_eq!(
            retire(&restarted, &binding).await.unwrap(),
            PoolRemovalStatus::Removed
        );
    }
    let state = fixture.state.lock().unwrap();
    assert!(state.lose.is_empty());
    assert_eq!(
        state
            .calls
            .iter()
            .filter_map(|(call, _)| call.starts_with("DELETE ").then_some(call.clone()))
            .collect::<Vec<_>>(),
        deletes
    );
    assert_eq!(state.rows, expected);
}

#[tokio::test]
async fn restarted_retirement_finishes_with_only_the_original_template_left() {
    let fixture = Fixture::new().await;
    let binding = configured_for_retirement(&fixture).await;
    let (pool, template) = definitions(&binding);
    assert_eq!(
        retire(&fixture.client, &binding).await.unwrap(),
        PoolRemovalStatus::PendingPoolDeletion
    );
    {
        let state = fixture.state.lock().unwrap();
        assert!(!state.rows.contains_key(&pool));
        assert_eq!(
            state.rows[&template]["metadata"]["uid"],
            binding.template_uid
        );
    }
    let restarted = fresh_client(&fixture);
    assert_eq!(
        retire(&restarted, &binding).await.unwrap(),
        PoolRemovalStatus::PendingTemplateDeletion
    );
    assert_eq!(
        retire(&restarted, &binding).await.unwrap(),
        PoolRemovalStatus::Removed
    );
    assert!(!fixture.state.lock().unwrap().rows.contains_key(&template));
}

#[tokio::test]
async fn retirement_retries_each_delete_precondition_with_a_fresh_version() {
    for pool_conflict in [true, false] {
        for code in [409, 412] {
            let fixture = Fixture::new().await;
            let binding = configured_for_retirement(&fixture).await;
            let (pool, template) = definitions(&binding);
            let (path, uid, next) = if pool_conflict {
                (&pool, &binding.uid, PoolRemovalStatus::PendingPoolDeletion)
            } else {
                assert_eq!(
                    retire(&fixture.client, &binding).await.unwrap(),
                    PoolRemovalStatus::PendingPoolDeletion
                );
                (
                    &template,
                    &binding.template_uid,
                    PoolRemovalStatus::PendingTemplateDeletion,
                )
            };
            let delete = format!("DELETE {path}");
            let mut before = {
                let mut state = fixture.state.lock().unwrap();
                state.calls.clear();
                if code == 409 {
                    state.conflict.push(delete.clone());
                } else {
                    state.precondition_failed.push(delete.clone());
                }
                state.rows[path].clone()
            };

            assert!(
                matches!(
                    retire(&fixture.client, &binding).await,
                    Err(AdapterError::Unavailable(_))
                ),
                "{code} {path}"
            );
            let fresh_version = {
                let state = fixture.state.lock().unwrap();
                assert!(state.conflict.is_empty() && state.precondition_failed.is_empty());
                let fresh_version = state.rows[path]["metadata"]["resourceVersion"].clone();
                assert_ne!(fresh_version, before["metadata"]["resourceVersion"]);
                before["metadata"]["resourceVersion"] = fresh_version.clone();
                assert_eq!(state.rows[path], before);
                fresh_version
            };

            let restarted = fresh_client(&fixture);
            assert_eq!(retire(&restarted, &binding).await.unwrap(), next);
            if pool_conflict {
                assert_eq!(
                    retire(&restarted, &binding).await.unwrap(),
                    PoolRemovalStatus::PendingTemplateDeletion
                );
            }
            assert_eq!(
                retire(&restarted, &binding).await.unwrap(),
                PoolRemovalStatus::Removed
            );
            let state = fixture.state.lock().unwrap();
            let deletes: Vec<_> = state
                .calls
                .iter()
                .enumerate()
                .filter(|(_, (call, _))| call == &delete)
                .collect();
            assert_eq!(deletes.len(), 2);
            let (first_index, (_, first_delete)) = deletes[0];
            let (second_index, (_, second_delete)) = deletes[1];
            assert_eq!(first_delete["preconditions"]["uid"], uid.as_str());
            assert_eq!(second_delete["preconditions"]["uid"], uid.as_str());
            assert_eq!(
                second_delete["preconditions"]["resourceVersion"],
                fresh_version
            );
            assert!(state.calls[first_index + 1..second_index]
                .iter()
                .any(|(call, _)| call == &format!("GET {path}")));
            assert!(!state.rows.contains_key(&pool) && !state.rows.contains_key(&template));
        }
    }
}

#[tokio::test]
async fn retirement_preserves_live_and_paused_retained_homes_and_foreign_resources() {
    for paused in [false, true] {
        let fixture = Fixture::new().await;
        let claim = assigned_spec(&fixture, &super::selection_read_tests::spec()).await;
        let binding = &claim.request.pool;
        let home = adopted(&fixture, &claim).await;
        if paused {
            let client = super::runtime_tests::client(&fixture, false);
            let request = super::runtime_tests::request(&home, 1);
            let handle = client
                .admit_pool_runtime(&claim, &home, &request)
                .await
                .unwrap();
            client.suspend(&handle, &request).await.unwrap();
        } else {
            fixture.state.lock().unwrap().rows.insert(
                "/api/v1/namespaces/cma-test/pods/retained".into(),
                json!({
                    "apiVersion":"v1", "kind":"Pod",
                    "metadata":{"name":"retained","namespace":"cma-test","uid":"retained-pod",
                        "resourceVersion":"210","ownerReferences":[{"apiVersion":super::API_VERSION,
                            "kind":"Sandbox","name":"warm-member","uid":"member-uid","controller":true}]},
                    "status":{"phase":"Running"}
                }),
            );
        }
        fixture.client.resize(binding, 0).await.unwrap();
        let mut expected = {
            let mut state = fixture.state.lock().unwrap();
            state.rows.insert(
                endpoint("sandboxes", "foreign"),
                json!({"apiVersion":super::API_VERSION, "kind":"Sandbox",
                    "metadata":{"name":"foreign","namespace":"cma-test","uid":"foreign-member","resourceVersion":"210"}}),
            );
            state.rows.insert(
                "/api/v1/namespaces/cma-test/pods/foreign".into(),
                json!({"apiVersion":"v1","kind":"Pod",
                    "metadata":{"name":"foreign","namespace":"cma-test","uid":"foreign-pod",
                        "resourceVersion":"211","ownerReferences":[{"apiVersion":super::API_VERSION,
                            "kind":"Sandbox","name":"foreign","uid":"foreign-member","controller":true}]}}),
            );
            assert!(state.rows.contains_key(MEMBER) && state.rows.contains_key(VOLUME));
            state.calls.clear();
            state.rows.clone()
        };
        let (pool, template) = definitions(binding);
        expected.remove(&pool).unwrap();
        expected.remove(&template).unwrap();
        assert_eq!(
            retire(&fixture.client, binding).await.unwrap(),
            PoolRemovalStatus::PendingPoolDeletion
        );
        assert_eq!(
            retire(&fixture.client, binding).await.unwrap(),
            PoolRemovalStatus::PendingTemplateDeletion
        );
        assert_eq!(
            retire(&fixture.client, binding).await.unwrap(),
            PoolRemovalStatus::Removed
        );
        let state = fixture.state.lock().unwrap();
        assert_eq!(state.rows, expected, "paused={paused}");
        let deletes: Vec<_> = state
            .calls
            .iter()
            .filter_map(|(call, _)| call.starts_with("DELETE ").then_some(call.clone()))
            .collect();
        assert_eq!(
            deletes,
            [format!("DELETE {pool}"), format!("DELETE {template}")]
        );
    }
}

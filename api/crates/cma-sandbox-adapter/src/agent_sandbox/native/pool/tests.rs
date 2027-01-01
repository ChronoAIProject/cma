use super::fixture::{seed_path, Fixture};
use super::*;
use serde_json::json;
use std::collections::BTreeMap;

pub(in crate::agent_sandbox) fn spec() -> NativePoolSpec {
    NativePoolSpec {
        cold_canary: false,
        generation: 0,
        image: cma_runtime_wire::runtime::RuntimeImage {
            uri: format!("registry.example/runtime@sha256:{}", "a".repeat(64)),
            labels: BTreeMap::from([
                (
                    cma_runtime_wire::runtime_versions::RUNTIME_CONTRACT_LABEL.into(),
                    cma_runtime_wire::runtime_versions::RUNTIME_CONTRACT_VERSION.into(),
                ),
                (
                    cma_runtime_wire::runtime_bootstrap::RUNTIME_BOOTSTRAP_LABEL.into(),
                    "1".into(),
                ),
            ]),
        },
        cpu_millis: 750,
        memory_mib: 1536,
        home: HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "cma-home".into(),
            capacity_gib: 4,
            template_name: "seed".into(),
            template_generation: "seed-uid".into(),
        },
    }
}

pub(super) fn request(binding: NativePoolBinding) -> NativePoolClaimRequest {
    NativePoolClaimRequest {
        home: crate::HomeVolumeRequest {
            scope: binding.spec.home.is_native_vct().then(|| {
                crate::HomeVolumeScope::from_authority(
                    "native-vct-empty-v1",
                    &["fixture", "cma-test", "cma-test"],
                )
                .unwrap()
            }),
            volume_id: "home-one".into(),
            sandbox_id: "sbx_one".into(),
            policy: binding.spec.home.clone(),
        },
        pool: binding,
        runtime_generation: 1,
    }
}

#[tokio::test]
async fn numbered_claim_refuses_missing_key_before_missing_provider_scope() {
    use std::sync::Arc;

    use crate::agent_sandbox::native::allocation_rollback::tests::Journal;
    use crate::create_allocation::{with_allocation_dispatch, CreateAllocation};

    let fixture = Fixture::new().await;
    assert!(fixture.client.create_scope.is_none());
    let binding = fixture.client.configure(&spec(), 1).await.unwrap().binding;
    let request = request(binding);
    let key = format!("sbx-{}", request.home.sandbox_id);
    let allocation = CreateAllocation {
        sandbox_id: request.home.sandbox_id.clone(),
        allocation_id: key.clone(),
        operation_id: "fixture-create".into(),
        originating_fence: 1,
        runtime_generation: request.runtime_generation,
    };
    let before = fixture.state.lock().unwrap().calls.len();
    let journal = Arc::new(Journal::default());
    let missing_key = with_allocation_dispatch(
        allocation.clone(),
        journal.clone(),
        fixture.client.claim(&request),
    )
    .await;
    assert!(
        matches!(missing_key, Err(crate::AdapterError::Rejected(reason))
        if reason == "journaled Claim lacks an admitted allocation key")
    );
    let missing_scope = with_allocation_dispatch(
        allocation,
        journal,
        fixture.client.claim_named(&request, &key),
    )
    .await;
    assert!(
        matches!(missing_scope, Err(crate::AdapterError::Rejected(reason))
        if reason == "journaled Claim lacks its compute provider scope")
    );
    assert!(fixture.state.lock().unwrap().calls[before..]
        .iter()
        .all(|(call, _)| call.starts_with("GET ")));
}

#[test]
fn sandbox_spec_comparison_accepts_kubernetes_canonicalization_only_for_defaults_and_quantities() {
    let desired = json!({
        "hostNetwork": false,
        "hostPID": false,
        "containers": [{
            "resources": {
                "requests": {"cpu": "1000m", "memory": "1024Mi"},
                "limits": {"cpu": "1000m", "memory": "1024Mi"}
            }
        }]
    });
    let actual = json!({
        "containers": [{
            "resources": {
                "requests": {"cpu": "1", "memory": "1Gi"},
                "limits": {"cpu": "1", "memory": "1Gi"}
            }
        }]
    });
    assert!(model::contains(&actual, &desired));

    let mut changed = actual.clone();
    changed["containers"][0]["resources"]["limits"]["memory"] = json!("2Gi");
    assert!(!model::contains(&changed, &desired));

    let mut identity = actual;
    identity["containers"][0]["resources"]["requests"]["cpu"] = json!("1000");
    assert!(!model::contains(&identity, &desired));

    let desired_init = json!({
        "initContainers": [{
            "resources": {
                "requests": {"cpu": "10m", "memory": "16Mi"},
                "limits": {"cpu": "1000m", "memory": "2048Mi"}
            }
        }]
    });
    let legacy_init = json!({
        "initContainers": [{
            "resources": {
                "requests": {"cpu": "10m", "memory": "16Mi"},
                "limits": {"cpu": "100m", "memory": "64Mi"}
            }
        }]
    });
    assert!(model::contains(&legacy_init, &desired_init));

    let mut wrong_init = legacy_init;
    wrong_init["initContainers"][0]["resources"]["limits"]["cpu"] = json!("200m");
    assert!(!model::contains(&wrong_init, &desired_init));
}

#[test]
fn pool_spec_refuses_invalid_inputs_in_the_original_order() {
    let admit: fn(&cma_runtime_wire::runtime::RuntimeImage) -> crate::Result<()> = |_| Ok(());
    let mut original = spec();
    assert_eq!(
        original
            .validate_with(|_| Err(rejected("original image refusal")))
            .unwrap_err(),
        rejected("original image refusal")
    );

    original.cold_canary = true;
    original.image.uri = "missing-digest".into();
    assert_eq!(
        original.validate_with(admit).unwrap_err(),
        rejected("runtime canary pools require native full-home allocation")
    );
    original.home.mode = crate::HomeVolumeMode::NativeVctFullHomeV2;
    original.home.template_name.clear();
    original.home.template_generation.clear();
    assert_eq!(
        original.validate_with(admit).unwrap_err(),
        rejected("image does not support full /home initialization")
    );
    original.image.labels.insert(
        cma_runtime_wire::runtime_bootstrap::RUNTIME_HOME_LAYOUT_LABEL.into(),
        cma_runtime_wire::runtime_versions::RUNTIME_HOME_LAYOUT_VERSION.into(),
    );
    original
        .image
        .labels
        .insert("fixture".into(), "a".repeat(65_537));
    assert_eq!(
        original.validate_with(admit).unwrap_err(),
        rejected("native pool configuration exceeds its bound")
    );
    original.image.labels.remove("fixture");
    assert_eq!(
        original.validate_with(admit).unwrap_err(),
        rejected("pool image must be pinned by digest")
    );
    original.image.uri = format!("image\u{2003}suffix@sha256:{}", "c".repeat(64));
    assert_eq!(
        original.validate_with(admit).unwrap_err(),
        rejected("invalid native warm pool configuration")
    );
    original.image.uri = format!("image@sha256:{}", "c".repeat(64));
    assert_eq!(original.validate_with(admit), Ok(()));
}

#[tokio::test]
async fn pool_prewarms_independent_seeded_disks_without_tenant_identity_and_replays_lost_writes() {
    let fixture = Fixture::new().await;
    fixture.lost("POST", "sandboxtemplates");
    fixture.lost("POST", "sandboxwarmpools");
    let pool = fixture.client.configure(&spec(), 2).await.unwrap();
    assert!(!pool.observed);
    assert_eq!(pool.ready_replicas, 0);
    let template = fixture.row("sandboxtemplates", &pool.binding.template_name);
    assert_eq!(
        template["spec"]["podTemplate"]["spec"]["automountServiceAccountToken"],
        false
    );
    let container = &template["spec"]["podTemplate"]["spec"]["containers"][0];
    assert_eq!(
        container["command"],
        json!(["/usr/local/bin/layer4-runtime", "--wait-for-assignment"])
    );
    assert_eq!(container["env"].as_array().unwrap().len(), 1);
    assert_eq!(
        container["env"][0]["valueFrom"]["fieldRef"]["fieldPath"],
        "metadata.uid"
    );
    assert!(container["readinessProbe"].get("tcpSocket").is_none());
    assert_eq!(container["readinessProbe"]["exec"]["command"][1], "-S");
    assert!(container["volumeMounts"]
        .as_array()
        .unwrap()
        .iter()
        .all(|v| v["name"] == "home"));
    assert!(template["spec"]["podTemplate"]["spec"]
        .get("volumes")
        .is_none());
    let volume = &template["spec"]["volumeClaimTemplates"][0];
    assert_eq!(volume["metadata"]["name"], "home");
    assert_eq!(volume["spec"]["dataSource"]["name"], "seed");
    assert_eq!(
        volume["metadata"]["annotations"]["cma/pool-seed-uid"],
        "seed-uid"
    );
    assert_eq!(volume["spec"]["accessModes"], json!(["ReadWriteOncePod"]));
    assert!(!template
        .to_string()
        .contains(&fixture.client.config.control_key));
    assert!(!template
        .to_string()
        .contains("CHRONO_RUNTIME_CONTROL_TOKEN"));
    assert!(!template.to_string().contains("CHRONO_SANDBOX_ID"));
    assert_eq!(fixture.client.configure(&spec(), 2).await.unwrap(), pool);

    fixture.lost("PATCH", "sandboxwarmpools");
    let scaled = fixture.client.configure(&spec(), 4).await.unwrap();
    assert_eq!(scaled.binding, pool.binding);
    assert_eq!(scaled.desired_replicas, 4);
    fixture.edit("sandboxwarmpools", &scaled.binding.name, |row| {
        row["status"] = json!({"observedGeneration":1,"readyReplicas":4})
    });
    assert_eq!(
        fixture
            .client
            .configure(&spec(), 4)
            .await
            .unwrap()
            .ready_replicas,
        0
    );
    fixture.edit("sandboxwarmpools", &scaled.binding.name, |row| {
        row["status"]["observedGeneration"] = row["metadata"]["generation"].clone()
    });
    assert_eq!(
        fixture
            .client
            .configure(&spec(), 4)
            .await
            .unwrap()
            .ready_replicas,
        4
    );
    let state = fixture.state.lock().unwrap();
    assert_eq!(state.rows.len(), 3);
    assert_eq!(
        state
            .calls
            .iter()
            .filter(|(c, _)| c.starts_with("POST "))
            .count(),
        2
    );
    assert_eq!(
        state
            .calls
            .iter()
            .filter(|(c, _)| c.starts_with("PATCH "))
            .count(),
        1
    );
}

#[tokio::test]
async fn legacy_pool_seed_read_preserves_identity_and_provider_refusals() {
    let fixture = Fixture::new().await;
    let original = fixture.state.lock().unwrap().rows[seed_path()].clone();
    for (field, value) in [
        ("/metadata/uid", json!("replacement")),
        ("/metadata/uid", json!(null)),
        ("/metadata/deletionTimestamp", json!("2026-01-01T00:00:00Z")),
        ("/metadata/annotations/cma~1home-seed-format", json!("2")),
        ("/metadata/annotations", json!({})),
        ("/status/readyToUse", json!(false)),
        ("/status/readyToUse", json!("true")),
        ("/status", json!({})),
    ] {
        let mut row = original.clone();
        if field == "/metadata/deletionTimestamp" {
            row["metadata"]["deletionTimestamp"] = value;
        } else {
            *row.pointer_mut(field).unwrap() = value;
        }
        let before = {
            let mut state = fixture.state.lock().unwrap();
            state.rows.insert(seed_path().into(), row);
            state.calls.len()
        };
        assert_eq!(
            fixture.client.configure(&spec(), 1).await.unwrap_err(),
            rejected("native pool home seed is unavailable or changed identity"),
            "{field}"
        );
        let state = fixture.state.lock().unwrap();
        assert_eq!(
            state.calls[before..],
            [(format!("GET {}", seed_path()), json!(null))]
        );
    }
    let before = {
        let mut state = fixture.state.lock().unwrap();
        state.rows.remove(seed_path());
        state.calls.len()
    };
    assert_eq!(
        fixture.client.configure(&spec(), 1).await.unwrap_err(),
        unavailable("Kubernetes Sandbox operation failed")
    );
    let state = fixture.state.lock().unwrap();
    assert_eq!(
        state.calls[before..],
        [(format!("GET {}", seed_path()), json!(null))]
    );
}

#[tokio::test]
async fn pool_refuses_unverified_images_seed_replacements_foreign_objects_and_spec_drift() {
    let fixture = Fixture::new().await;
    let mut invalid = spec();
    invalid
        .image
        .labels
        .remove(cma_runtime_wire::runtime_bootstrap::RUNTIME_BOOTSTRAP_LABEL);
    assert!(fixture.client.configure(&invalid, 1).await.is_err());
    assert!(fixture.client.configure(&spec(), 1001).await.is_err());
    assert!(fixture.state.lock().unwrap().calls.is_empty());
    fixture
        .state
        .lock()
        .unwrap()
        .rows
        .get_mut(seed_path())
        .unwrap()["metadata"]["uid"] = json!("replacement");
    assert!(fixture.client.configure(&spec(), 1).await.is_err());
    assert!(fixture
        .state
        .lock()
        .unwrap()
        .calls
        .iter()
        .all(|(c, _)| c.starts_with("GET ")));

    for field in ["owner", "image", "template_uid", "seed_uid"] {
        let fixture = Fixture::new().await;
        let binding = fixture.client.configure(&spec(), 1).await.unwrap().binding;
        match field {
            "owner" => fixture.edit("sandboxwarmpools", &binding.name, |v| {
                v["metadata"]["labels"][OWNER_LABEL] = json!("foreign")
            }),
            "image" => fixture.edit("sandboxtemplates", &binding.template_name, |v| {
                v["spec"]["podTemplate"]["spec"]["containers"][0]["image"] = json!("foreign:tag")
            }),
            "template_uid" => fixture.edit("sandboxtemplates", &binding.template_name, |v| {
                v["metadata"]["uid"] = json!("replacement")
            }),
            _ => {
                fixture
                    .state
                    .lock()
                    .unwrap()
                    .rows
                    .get_mut(seed_path())
                    .unwrap()["metadata"]["uid"] = json!("replacement")
            }
        }
        let before = fixture.state.lock().unwrap().calls.len();
        assert!(
            fixture.client.configure(&spec(), 3).await.is_err(),
            "{field}"
        );
        assert!(fixture.state.lock().unwrap().calls[before..]
            .iter()
            .all(|(c, _)| c.starts_with("GET ")));
    }
}

#[tokio::test]
async fn claim_has_no_cold_overrides_and_pins_receipted_identity_across_retries_and_deletion() {
    let fixture = Fixture::new().await;
    let binding = fixture.client.configure(&spec(), 2).await.unwrap().binding;
    let request = request(binding);
    fixture.lost("POST", "sandboxclaims");
    let original = fixture.client.claim(&request).await.unwrap();
    assert_eq!(fixture.client.claim(&request).await.unwrap(), original);
    let posted = fixture.row("sandboxclaims", &original.name);
    assert_eq!(posted["spec"], json!({"warmPoolRef":{"name":request.pool.name}}));
    assert_eq!(posted["metadata"]["annotations"]["cma/native-pool-config"],
        crate::provider_request_digest(&request).unwrap());
    assert_eq!(posted["metadata"]["annotations"]["cma/pool-claim-request"],
        serde_json::to_string(&request).unwrap());
    for annotation in ["cma/op-id", "cma/op-fence", "cma/pool-claim-key"] {
        assert!(posted["metadata"]["annotations"].get(annotation).is_none());
    }
    fixture.edit("sandboxclaims", &original.name, |v| {
        v["status"] = json!({"sandbox":{"name":"member-one"}})
    });
    let assigned = fixture.client.observe_claim(&original).await.unwrap();
    assert_eq!(assigned.sandbox_name.as_deref(), Some("member-one"));
    fixture.edit("sandboxclaims", &original.name, |v| {
        v["status"]["sandbox"]["name"] = json!("other-member")
    });
    assert!(fixture.client.observe_claim(&assigned).await.is_err());
    assert!(fixture.client.delete_claim(&assigned).await.is_err());
    fixture.edit("sandboxclaims", &original.name, |v| {
        v["status"]["sandbox"]["name"] = json!("member-one")
    });

    // Existing claim recovery needs its recorded authority, even after pool scale-down.
    fixture.client.configure(&spec(), 0).await.unwrap();
    assert_eq!(
        fixture.client.claim(&request).await.unwrap().uid,
        original.uid
    );
    fixture.client.delete_claim(&assigned).await.unwrap();
    fixture.client.delete_claim(&assigned).await.unwrap();
    assert!(fixture.client.observe_claim(&assigned).await.is_err());
    let state = fixture.state.lock().unwrap();
    assert_eq!(
        state
            .calls
            .iter()
            .filter(|(c, _)| c.starts_with("POST ") && c.ends_with("/sandboxclaims"))
            .count(),
        1
    );
    assert_eq!(
        state
            .calls
            .iter()
            .filter(|(c, _)| c.starts_with("DELETE "))
            .count(),
        1
    );
}

#[tokio::test]
async fn pool_can_scale_to_zero_after_seed_retirement_but_cannot_allocate_new_claims() {
    let fixture = Fixture::new().await;
    let original = fixture.client.configure(&spec(), 2).await.unwrap();
    fixture.state.lock().unwrap().rows.remove(seed_path());
    let stopped = fixture.client.configure(&spec(), 0).await.unwrap();
    assert_eq!(stopped.binding, original.binding);
    assert_eq!(stopped.desired_replicas, 0);
    assert!(fixture
        .client
        .claim(&request(stopped.binding))
        .await
        .is_err());
    assert!(fixture.client.configure(&spec(), 1).await.is_err());
}

#[tokio::test]
async fn claim_receipt_uses_v2_only_for_the_original_name_and_refuses_changed_binding() {
    let fixture = Fixture::new().await;
    let binding = fixture.client.configure(&spec(), 1).await.unwrap().binding;
    let request = request(binding);
    let config = &fixture.client.config;
    let retained = fixture.client.claim(&request).await.unwrap();
    let original = model::claim(config, &request).unwrap();
    let v2_name = home_origin::v2_claim_name(
        &config.deployment,
        &request.home.sandbox_id,
        request.runtime_generation,
    );

    let mut receipt = retained.clone();
    receipt.name = format!("{v2_name}-other");
    assert_eq!(
        serde_json::to_value(model::claim_for_receipt(config, &receipt).unwrap()).unwrap(),
        serde_json::to_value(&original).unwrap()
    );
    receipt.name = v2_name.clone();
    let mut expected_v2 = original;
    expected_v2.metadata.name = Some(v2_name.clone());
    assert_eq!(
        serde_json::to_value(model::claim_for_receipt(config, &receipt).unwrap()).unwrap(),
        serde_json::to_value(expected_v2).unwrap()
    );

    let mut fence = V2ClaimFence {
        claim_name: v2_name.clone(),
        op_id: "original-operation".into(),
        op_fence: 7,
        claim_key: "c".repeat(64),
    };
    assert_eq!(
        model::claim_v2(config, &request, &fence).unwrap().metadata.name,
        Some(v2_name)
    );
    fence.claim_name = "other-valid-claim".into();
    assert_eq!(
        model::claim_v2(config, &request, &fence).unwrap_err(),
        rejected("native v2 claim name does not match deterministic claim key")
    );

    for field in ["digest", "pool", "template"] {
        let mut changed = request.clone();
        match field {
            "digest" => changed.pool.config_sha256 = "c".repeat(64),
            "pool" => changed.pool.name = "other-pool".into(),
            "template" => changed.pool.template_name = "other-template".into(),
            _ => unreachable!(),
        }
        assert_eq!(
            model::claim(config, &changed).unwrap_err(),
            rejected("native pool binding belongs to another configuration"),
            "{field}"
        );
    }
}

#[tokio::test]
async fn claim_rejects_replaced_pool_or_claim_and_changed_admission_without_allocating_again() {
    for change in [
        "pool_uid",
        "template_uid",
        "claim_uid",
        "environment",
        "request",
    ] {
        let fixture = Fixture::new().await;
        let binding = fixture.client.configure(&spec(), 1).await.unwrap().binding;
        let mut request = request(binding.clone());
        if change == "pool_uid" || change == "template_uid" {
            let (kind, name) = if change == "pool_uid" {
                ("sandboxwarmpools", &binding.name)
            } else {
                ("sandboxtemplates", &binding.template_name)
            };
            fixture.edit(kind, name, |v| v["metadata"]["uid"] = json!("replacement"));
            assert!(fixture.client.claim(&request).await.is_err());
            assert!(fixture
                .state
                .lock()
                .unwrap()
                .calls
                .iter()
                .all(|(c, _)| !c.ends_with("/sandboxclaims") || !c.starts_with("POST ")));
            continue;
        }
        let original = fixture.client.claim(&request).await.unwrap();
        match change {
            "claim_uid" => {
                fixture.edit("sandboxclaims", &original.name, |v| {
                    v["metadata"]["uid"] = json!("replacement")
                });
                assert!(fixture.client.observe_claim(&original).await.is_err());
                assert!(fixture.client.delete_claim(&original).await.is_err());
            }
            "environment" => {
                fixture.edit("sandboxclaims", &original.name, |v| {
                    v["spec"]["env"] = json!([{"name":"TENANT","value":"other"}])
                });
                assert!(fixture.client.claim(&request).await.is_err());
            }
            _ => {
                request.home.volume_id = "other-home".into();
                assert!(fixture.client.claim(&request).await.is_err());
            }
        }
        assert_eq!(
            fixture
                .state
                .lock()
                .unwrap()
                .calls
                .iter()
                .filter(|(c, _)| c.starts_with("POST ") && c.ends_with("/sandboxclaims"))
                .count(),
            1
        );
    }
}

#[tokio::test]
async fn retained_claim_admission_checks_each_pull_secret() {
    let fixture = Fixture::new().await;
    let binding = fixture.client.configure(&spec(), 1).await.unwrap().binding;
    let mut retained = request(binding);
    retained.pool.pod_policy.image_pull_secrets = vec!["secret-a".into(), "secret-b".into()];
    assert_eq!(retained.validate(), Ok(()));
    for index in [0, 1] {
        let mut rejected_request = retained.clone();
        rejected_request.pool.pod_policy.image_pull_secrets[index] = "Bad".into();
        assert_eq!(
            rejected_request.validate(),
            Err(rejected("invalid native pool claim authority")),
        );
    }
}

#[test]
fn retained_pool_spec_keeps_historical_generation_encoding() {
    let original = spec();
    let encoded = serde_json::to_value(&original).unwrap();
    assert!(encoded.get("generation").is_none());
    let updated = original.with_generation(u64::MAX);
    let mut expected = encoded;
    expected["generation"] = json!(u64::MAX);
    assert_eq!(serde_json::to_value(&updated).unwrap(), expected);
    assert!(original.same_logical_shape(&updated));
    let mut changed = updated;
    changed.home.capacity_gib += 1;
    assert!(!original.same_logical_shape(&changed));
}

#[test]
fn native_claim_errors_keep_the_existing_adapter_routes() {
    use crate::{
        native_claims::NativeClaimError, pool_model_verify::PoolVerificationError,
    };

    let throttled = NativeClaimError::Provider(kube::Error::Api(
        serde_json::from_value(json!({
            "status": "Failure", "message": "fixture", "reason": "TooManyRequests", "code": 429,
        }))
        .unwrap(),
    ));
    assert!(matches!(crate::AdapterError::from(throttled),
        crate::AdapterError::AtCapacity(detail) if detail == "Kubernetes API throttled the request"));
    assert!(
        matches!(crate::AdapterError::from(NativeClaimError::Shape(PoolVerificationError::Identity)),
        crate::AdapterError::Rejected(detail) if detail == "native pool resource identity does not match")
    );
    assert!(matches!(
        crate::AdapterError::from(NativeClaimError::Shape(
            PoolVerificationError::ConfigurationDrift
        )),
        crate::AdapterError::NativePoolConfigurationDrift
    ));
    assert!(
        matches!(crate::AdapterError::from(NativeClaimError::Shape(PoolVerificationError::Conflict)),
        crate::AdapterError::Rejected(detail) if detail == "native pool resource conflicts with its recorded configuration")
    );
    assert!(
        matches!(crate::AdapterError::from(NativeClaimError::Rejected("fixture refused")),
        crate::AdapterError::Rejected(detail) if detail == "fixture refused")
    );
    assert!(
        matches!(crate::AdapterError::from(NativeClaimError::Unavailable("fixture pending")),
        crate::AdapterError::Unavailable(detail) if detail == "fixture pending")
    );
}

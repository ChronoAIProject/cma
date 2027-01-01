use super::{
    fixture::{seed_path, Fixture},
    tests::spec,
    *,
};
use serde_json::json;

fn ready(fixture: &Fixture, binding: &NativePoolBinding, count: u32) {
    fixture.edit("sandboxwarmpools", &binding.name, |row| {
        row["status"] =
            json!({"observedGeneration":row["metadata"]["generation"],"readyReplicas":count});
    });
}

#[tokio::test]
async fn snapshot_keeps_readiness_and_target_error_order() {
    let fixture = Fixture::new().await;
    let pool = fixture.client.configure(&spec(), 2).await.unwrap();
    let mut row = fixture.row("sandboxwarmpools", &pool.binding.name);
    row["metadata"]["generation"] = json!(7);
    row["spec"]["replicas"] = json!(1001);
    row["status"] = json!({"observedGeneration": 7, "readyReplicas": null});
    let snapshot = |row| {
        let object = serde_json::from_value(row).unwrap();
        super::management::status(pool.binding.clone(), &object)
    };
    assert!(
        matches!(snapshot(row.clone()), Err(crate::AdapterError::Unavailable(message))
        if message == "native pool readiness is invalid")
    );
    row["status"]["observedGeneration"] = json!(6);
    assert!(
        matches!(snapshot(row.clone()), Err(crate::AdapterError::Rejected(message))
        if message == "native warm pool has an invalid replica target")
    );
    row["spec"]["replicas"] = json!(1000);
    let stale = snapshot(row.clone()).unwrap();
    assert_eq!(
        (stale.observed, stale.desired_replicas, stale.ready_replicas),
        (false, 1000, 0)
    );
    row["status"] = json!({"observedGeneration": 7, "readyReplicas": 10_000});
    let fresh = snapshot(row).unwrap();
    assert_eq!(
        (fresh.observed, fresh.desired_replicas, fresh.ready_replicas),
        (true, 1000, 10_000)
    );
}

#[tokio::test]
async fn planned_creation_keeps_pod_policy_after_lost_ack_and_rejects_other_scope() {
    let fixture = Fixture::new().await;
    let plan = fixture.client.plan(&spec()).unwrap();
    let first = fixture.client.configure_planned(&plan, 0).await.unwrap();
    let mut restarted = fixture.client.clone();
    restarted.config.service_account = "new-runtime".into();
    assert_eq!(restarted.configure_planned(&plan, 0).await.unwrap(), first);
    let mut foreign = plan.clone();
    foreign.namespace = "another-namespace".into();
    assert!(restarted.configure_planned(&foreign, 1).await.is_err());
    let mut changed = plan;
    changed.pod_policy.service_account = "unrecorded".into();
    assert!(restarted.configure_planned(&changed, 1).await.is_err());
    assert_eq!(fixture.client.inventory().await.unwrap().len(), 1);
}

#[tokio::test]
async fn planned_configuration_refuses_foreign_scope_before_rebuilding() {
    let fixture = Fixture::new().await;
    let pool = &fixture.client;
    let original = pool.plan(&spec()).unwrap();
    let wrong_scope = crate::AdapterError::Rejected(
        "native pool configuration belongs to another authority".into(),
    );
    let mut invalid_spec = original.clone();
    invalid_spec.spec.cpu_millis = 0;
    let invalid = pool.plan(&invalid_spec.spec).unwrap_err();
    assert_ne!(invalid, wrong_scope);
    assert_eq!(
        pool.configure_planned(&invalid_spec, 0).await.unwrap_err(),
        invalid
    );

    for namespace in [true, false] {
        let mut foreign = invalid_spec.clone();
        if namespace {
            foreign.namespace = "foreign".into();
        } else {
            foreign.deployment = "foreign".into();
        }
        assert_eq!(
            pool.configure_planned(&foreign, 0).await.unwrap_err(),
            wrong_scope,
        );
    }
    let mut different_digest = original;
    different_digest.config_sha256 = "0".repeat(64);
    assert_eq!(
        pool.configure_planned(&different_digest, 0)
            .await
            .unwrap_err(),
        wrong_scope,
    );
    assert!(fixture.state.lock().unwrap().calls.is_empty());
}

#[tokio::test]
async fn inventory_reconstructs_exact_bindings_and_selection_requires_current_ready_policy() {
    let fixture = Fixture::new().await;
    assert!(fixture.client.inventory().await.unwrap().is_empty());
    let pool = fixture.client.configure(&spec(), 2).await.unwrap();
    assert_eq!(
        fixture.client.inventory().await.unwrap(),
        vec![pool.clone()]
    );
    assert!(fixture.client.select(&spec()).await.unwrap().is_none());
    ready(&fixture, &pool.binding, 2);
    assert_eq!(
        fixture.client.select(&spec()).await.unwrap(),
        Some(pool.binding.clone())
    );
    let mut changed = spec();
    changed.cpu_millis += 1;
    assert!(fixture.client.select(&changed).await.unwrap().is_none());
    let mut client = fixture.client.clone();
    client.config.service_account = "new-service-account".into();
    client.config.runtime_class = Some("new-runtime-class".into());
    client.config.image_pull_secrets = vec!["new-pull-secret".into()];
    assert_eq!(client.inventory().await.unwrap()[0].binding, pool.binding);
    assert!(client.select(&spec()).await.unwrap().is_none());
    // The original binding remains operable after deployment defaults change.
    fixture.lost("PATCH", "sandboxwarmpools");
    let scaled = client.resize(&pool.binding, 3).await.unwrap();
    assert_eq!(scaled.binding, pool.binding);
    assert_eq!(scaled.desired_replicas, 3);
    assert!(!scaled.observed);
    fixture.state.lock().unwrap().rows.remove(seed_path());
    assert_eq!(
        client
            .resize(&pool.binding, 0)
            .await
            .unwrap()
            .desired_replicas,
        0
    );
    assert!(client.resize(&pool.binding, 1).await.is_err());
    // Stale readiness cannot select a deliberately disabled pool.
    ready(&fixture, &pool.binding, 2);
    assert!(fixture.client.select(&spec()).await.unwrap().is_none());
}

#[tokio::test]
async fn resize_never_recreates_missing_or_replaced_pool_or_template() {
    for change in [
        "pool_missing",
        "template_missing",
        "pool_uid",
        "template_uid",
        "binding_digest",
        "binding_short_digest",
        "binding_name",
        "binding_template_name",
        "binding_pool_no_uid",
        "binding_template_no_uid",
    ] {
        let fixture = Fixture::new().await;
        let mut binding = fixture.client.configure(&spec(), 2).await.unwrap().binding;
        match change {
            "pool_missing" | "template_missing" => {
                let (kind, name) = if change == "pool_missing" {
                    ("sandboxwarmpools", &binding.name)
                } else {
                    ("sandboxtemplates", &binding.template_name)
                };
                fixture
                    .state
                    .lock()
                    .unwrap()
                    .rows
                    .remove(&format!("{}/{kind}/{name}", fixture::prefix()));
            }
            "pool_uid" => fixture.edit("sandboxwarmpools", &binding.name, |v| {
                v["metadata"]["uid"] = json!("replacement")
            }),
            "template_uid" => fixture.edit("sandboxtemplates", &binding.template_name, |v| {
                v["metadata"]["uid"] = json!("replacement")
            }),
            "binding_digest" => binding.config_sha256 = "f".repeat(64),
            "binding_short_digest" => binding.config_sha256 = "bad".into(),
            "binding_name" => binding.name = "another-pool".into(),
            "binding_template_name" => binding.template_name = "another-template".into(),
            "binding_pool_no_uid" => binding.uid.clear(),
            "binding_template_no_uid" => binding.template_uid.clear(),
            _ => unreachable!(),
        }
        let before = fixture.state.lock().unwrap().calls.len();
        let positive = fixture.client.resize(&binding, 1).await.unwrap_err();
        let zero = fixture.client.resize(&binding, 0).await.unwrap_err();
        assert_eq!(positive, zero, "{change}");
        let state = fixture.state.lock().unwrap();
        let calls = &state.calls[before..];
        if change.starts_with("binding_") {
            assert_eq!(
                positive,
                rejected("native pool binding has another configuration"),
                "{change}"
            );
            assert!(calls.is_empty(), "{change}: {calls:?}");
        } else {
            let expected = match change {
                "pool_missing" => crate::AdapterError::NativePoolDefinitionAbsent {
                    pool: true,
                    template: false,
                },
                "template_missing" => crate::AdapterError::NativePoolDefinitionAbsent {
                    pool: false,
                    template: true,
                },
                _ => crate::AdapterError::NativePoolBindingUidMismatch,
            };
            assert_eq!(positive, expected, "{change}");
            assert_eq!(calls.len(), 4, "{change}: {calls:?}");
            assert!(calls.iter().all(|(call, _)| call.starts_with("GET ")));
            assert!(calls.iter().all(|(call, _)| !call.ends_with(seed_path())));
        }
    }
}

#[tokio::test]
async fn resize_checks_seed_after_healthy_pair_or_drift_only() {
    let fixture = Fixture::new().await;
    let binding = fixture.client.configure(&spec(), 2).await.unwrap().binding;
    fixture
        .state
        .lock()
        .unwrap()
        .rows
        .get_mut(seed_path())
        .unwrap()["status"]["readyToUse"] = json!(false);
    let before = fixture.state.lock().unwrap().calls.len();
    assert_eq!(
        fixture.client.resize(&binding, 1001).await.unwrap_err(),
        rejected("native warm pool target exceeds its bound")
    );
    assert_eq!(fixture.state.lock().unwrap().calls.len(), before);
    for drift in [false, true] {
        if drift {
            fixture.edit("sandboxwarmpools", &binding.name, |row| {
                row["spec"]["updateStrategy"]["type"] = json!("foreign");
            });
        }
        for replicas in [1000, 0] {
            let before = fixture.state.lock().unwrap().calls.len();
            let result = fixture.client.resize(&binding, replicas).await;
            let state = fixture.state.lock().unwrap();
            let calls = &state.calls[before..];
            assert!(calls[..2]
                .iter()
                .all(|(call, _)| { call.starts_with("GET ") && !call.ends_with(seed_path()) }));
            match (drift, replicas) {
                (_, 1000) => {
                    assert_eq!(
                        result.unwrap_err(),
                        rejected("native pool home seed is unavailable or changed identity")
                    );
                    assert_eq!(calls.len(), 3);
                    assert_eq!(calls[2].0, format!("GET {}", seed_path()));
                }
                (false, 0) => {
                    assert_eq!(result.unwrap().desired_replicas, 0);
                    assert_eq!(calls.len(), 3);
                    assert!(calls[2].0.starts_with("PATCH "));
                }
                (true, 0) => {
                    assert_eq!(
                        result.unwrap_err(),
                        crate::AdapterError::NativePoolConfigurationDrift
                    );
                    assert_eq!(calls.len(), 2);
                }
                _ => unreachable!(),
            }
        }
    }
}

#[tokio::test]
async fn discovery_refuses_metadata_spec_readiness_or_template_identity_drift() {
    for change in [
        "definition_missing",
        "definition_oversized",
        "definition",
        "definition_unknown",
        "digest",
        "owner",
        "namespace",
        "template_uid",
        "image",
        "target",
        "ready",
    ] {
        let fixture = Fixture::new().await;
        let pool = fixture.client.configure(&spec(), 2).await.unwrap();
        ready(&fixture, &pool.binding, 2);
        let mut row = fixture.row("sandboxwarmpools", &pool.binding.name);
        match change {
            "definition_missing" => {
                row["metadata"]["annotations"]
                    .as_object_mut()
                    .unwrap()
                    .remove(DEFINITION_ANNOTATION);
            }
            "definition_oversized" => {
                row["metadata"]["annotations"][DEFINITION_ANNOTATION] = json!(" ".repeat(131_073));
            }
            "definition" => row["metadata"]["annotations"][DEFINITION_ANNOTATION] = json!("{}"),
            "definition_unknown" => {
                let mut def: serde_json::Value = serde_json::from_str(
                    row["metadata"]["annotations"][DEFINITION_ANNOTATION]
                        .as_str()
                        .unwrap(),
                )
                .unwrap();
                def["extra"] = json!(true);
                row["metadata"]["annotations"][DEFINITION_ANNOTATION] = json!(def.to_string());
            }
            "digest" => row["metadata"]["annotations"][DIGEST_ANNOTATION] = json!("f".repeat(64)),
            "owner" => row["metadata"]["labels"][OWNER_LABEL] = json!("foreign"),
            "namespace" => row["metadata"]["namespace"] = json!("foreign"),
            "template_uid" => fixture.edit("sandboxtemplates", &pool.binding.template_name, |v| {
                v["metadata"]["uid"] = json!("replacement")
            }),
            "image" => fixture.edit("sandboxtemplates", &pool.binding.template_name, |v| {
                v["spec"]["podTemplate"]["spec"]["containers"][0]["image"] = json!("foreign:tag")
            }),
            "target" => row["spec"]["replicas"] = json!(1001),
            _ => row["status"]["readyReplicas"] = json!(-1),
        }
        let dynamic: kube::api::DynamicObject = serde_json::from_value(row.clone()).unwrap();
        let error = fixture.client.discover(&dynamic).await.unwrap_err();
        match change {
            "definition_missing" | "definition_oversized" => assert!(
                matches!(error, crate::AdapterError::Rejected(message)
                    if message == "native pool definition is missing or exceeds its bound"),
                "{change}"
            ),
            "definition" | "definition_unknown" => assert!(
                matches!(error, crate::AdapterError::Rejected(message)
                    if message == "native pool definition is invalid"),
                "{change}"
            ),
            _ => {}
        }
        fixture
            .state
            .lock()
            .unwrap()
            .list_replies
            .push_back((200, page(vec![row], None, "1")));
        assert!(
            fixture.client.inventory().await.unwrap().is_empty(),
            "{change}"
        );
    }
}

fn page(items: Vec<serde_json::Value>, cursor: Option<&str>, version: &str) -> serde_json::Value {
    json!({"apiVersion":API_VERSION,"kind":"SandboxWarmPoolList",
        "metadata":{"resourceVersion":version,"continue":cursor},"items":items})
}

#[test]
fn inventory_error_preserves_provider_and_page_dispositions() {
    use super::management::pool_inventory_error;
    use crate::AdapterError::{AtCapacity, Rejected, Unavailable};
    use crate::claim_inventory_policy::InventoryPageError::*;
    use crate::management_inventory::PoolInventoryError;

    let throttled: kube::core::Status = serde_json::from_value(json!({
        "status": "Failure", "code": 429, "reason": "TooManyRequests", "message": "test quota"
    }))
    .unwrap();
    assert_eq!(
        pool_inventory_error(PoolInventoryError::Provider(kube::Error::Api(Box::new(
            throttled,
        )))),
        AtCapacity("Kubernetes API throttled the request".into()),
    );
    let discovery = Rejected("original template discovery refusal".into());
    assert_eq!(
        pool_inventory_error(PoolInventoryError::Discovery(discovery)),
        Rejected("original template discovery refusal".into())
    );
    for (error, expected) in [
        (
            MissingVersion,
            Unavailable("native pool inventory has no resource version".into()),
        ),
        (
            VersionChanged,
            Unavailable("native pool inventory changed between pages".into()),
        ),
        (
            RepeatedIdentity,
            Rejected("native pool inventory repeats an identity".into()),
        ),
        (
            MissingIdentity,
            Rejected("native pool inventory repeats an identity".into()),
        ),
        (
            IdentityLimit,
            Unavailable("native pool inventory exceeds its bound".into()),
        ),
        (
            ContinuationDidNotAdvance,
            Unavailable("native pool inventory did not advance".into()),
        ),
        (
            PageLimit,
            Unavailable("native pool inventory exceeds its page bound".into()),
        ),
    ] {
        assert_eq!(
            pool_inventory_error(PoolInventoryError::Page(error)),
            expected
        );
    }
}

#[test]
fn pool_target_errors_preserve_original_refusals() {
    use super::management::pool_target_error;
    use crate::AdapterError::{AtCapacity, NativePoolConfigurationDrift, Rejected};
    use crate::{
        management_target::PoolTargetError, pool_model_verify::PoolVerificationError,
    };

    let throttled: kube::core::Status = serde_json::from_value(json!({
        "status": "Failure", "code": 429, "reason": "TooManyRequests", "message": "fixture quota"
    }))
    .unwrap();
    for (raw, expected) in [
        (
            PoolTargetError::InvalidTarget,
            Rejected("native warm pool has an invalid replica target".into()),
        ),
        (
            PoolTargetError::Retiring,
            Rejected("native pool is retiring and refuses new admission".into()),
        ),
        (
            PoolTargetError::Replaced,
            Rejected("native pool UID changed during scaling".into()),
        ),
        (
            PoolTargetError::Verification(PoolVerificationError::Identity),
            Rejected("native pool resource identity does not match".into()),
        ),
        (
            PoolTargetError::Verification(PoolVerificationError::ConfigurationDrift),
            NativePoolConfigurationDrift,
        ),
        (
            PoolTargetError::Verification(PoolVerificationError::Conflict),
            Rejected("native pool resource conflicts with its recorded configuration".into()),
        ),
        (
            PoolTargetError::Provider(kube::Error::Api(Box::new(throttled))),
            AtCapacity("Kubernetes API throttled the request".into()),
        ),
    ] {
        assert_eq!(pool_target_error(raw), expected);
    }
}

#[tokio::test]
async fn inventory_requires_complete_consistent_nonduplicating_bounded_pages() {
    for failure in [
        "none",
        "error",
        "cycle",
        "version",
        "duplicate",
        "missing_version",
        "bound",
    ] {
        let fixture = Fixture::new().await;
        let binding = fixture.client.configure(&spec(), 1).await.unwrap().binding;
        let row = fixture.row("sandboxwarmpools", &binding.name);
        let mut pages = vec![(200, page(vec![row.clone()], Some("next"), "1"))];
        match failure {
            "none" => pages.push((200, page(vec![], None, "1"))),
            "error" => pages.push((500, json!({"apiVersion":"v1","kind":"Status","status":"Failure","reason":"InternalError","message":"fixture","code":500}))),
            "cycle" => pages.push((200, page(vec![], Some("next"), "1"))),
            "version" => pages.push((200, page(vec![], None, "2"))),
            "duplicate" => pages.push((200, page(vec![row], None, "1"))),
            "missing_version" => pages.push((200, page(vec![], None, ""))),
            _ => for n in 0..100 { pages.push((200, page(vec![], Some(&format!("next-{n}")), "1"))); },
        }
        fixture.state.lock().unwrap().list_replies.extend(pages);
        let result = fixture.client.inventory().await;
        if failure == "none" {
            assert_eq!(result.unwrap()[0].binding, binding);
        } else {
            assert!(result.is_err(), "{failure}");
        }
        let state = fixture.state.lock().unwrap();
        assert!(state
            .calls
            .iter()
            .filter(|(call, _)| call.ends_with("/sandboxwarmpools"))
            .all(|(call, _)| call.starts_with("GET ") || call.starts_with("POST ")));
        assert!(state.list_queries[1].contains("continue=next"));
    }
}

#[tokio::test]
async fn recorded_pool_definition_absence_checks_surviving_identity() {
    let fixture = Fixture::new().await;
    let binding = fixture.client.configure(&spec(), 2).await.unwrap().binding;
    let pool = format!(
        "{}/sandboxwarmpools/{}",
        super::fixture::prefix(),
        binding.name
    );
    let template = format!(
        "{}/sandboxtemplates/{}",
        super::fixture::prefix(),
        binding.template_name
    );
    for (missing, surviving) in [(&pool, &template), (&template, &pool)] {
        let original = fixture.state.lock().unwrap().rows.remove(missing).unwrap();
        let expected = crate::AdapterError::NativePoolDefinitionAbsent {
            pool: missing == &pool,
            template: missing == &template,
        };
        assert_eq!(
            fixture.client.bound_resources(&binding).await.unwrap_err(),
            expected
        );
        let old_uid = {
            let mut state = fixture.state.lock().unwrap();
            let object = state.rows.get_mut(surviving).unwrap();
            let uid = object["metadata"]["uid"].clone();
            object["metadata"]["uid"] = json!("replacement");
            uid
        };
        assert!(matches!(
            fixture.client.bound_resources(&binding).await,
            Err(crate::AdapterError::NativePoolBindingUidMismatch)
        ));
        {
            let mut state = fixture.state.lock().unwrap();
            state.rows.get_mut(surviving).unwrap()["metadata"]["uid"] = old_uid;
            state.rows.insert(missing.clone(), original);
        }
        fixture.client.bound_resources(&binding).await.unwrap();
    }
}

#[tokio::test]
async fn zero_list_mode_inventory_fails_closed_when_reflector_not_synced() {
    let fixture = Fixture::new().await;
    fixture.state.lock().unwrap().calls.clear();
    let zero_list = fixture.client.clone().with_zero_list_mode(true);
    let err = zero_list.inventory().await.unwrap_err();
    assert!(
        matches!(err, crate::AdapterError::Unavailable(ref msg) if msg == "warm pool reflector not synced"),
        "expected unsynced reflector unavailable error, got {err:?}"
    );
    assert!(
        fixture.state.lock().unwrap().calls.is_empty(),
        "zero-LIST pool inventory must fail closed with zero K8s LIST calls when reflector is not synced"
    );
}

#[tokio::test]
async fn discovery_keeps_missing_template_uid_and_identity_refusals_distinct() {
    let fixture = Fixture::new().await;
    let binding = fixture.client.configure(&spec(), 2).await.unwrap().binding;
    let row = fixture.row("sandboxwarmpools", &binding.name);
    let path = format!(
        "{}/sandboxtemplates/{}",
        super::fixture::prefix(),
        binding.template_name
    );
    fixture.state.lock().unwrap().rows.remove(&path).unwrap();
    let original: kube::api::DynamicObject = serde_json::from_value(row.clone()).unwrap();
    let absent = crate::AdapterError::NativePoolDefinitionAbsent { pool: false, template: true };
    assert_eq!(fixture.client.discover(&original).await.unwrap_err(), absent);
    for uid in [None, Some("")] {
        let mut changed = original.clone();
        let annotations = changed.metadata.annotations.as_mut().unwrap();
        annotations.remove("cma/pool-template-uid");
        if let Some(uid) = uid {
            annotations.insert("cma/pool-template-uid".into(), uid.into());
        }
        assert!(matches!(
            fixture.client.discover(&changed).await,
            Err(crate::AdapterError::Rejected(detail))
                if detail == "native pool template identity is missing"
        ));
        assert_eq!(
            super::discovery::verify_cached_pool(&fixture.client.config, &changed, None).unwrap_err(),
            absent
        );
    }
    let mut changed = original;
    changed.metadata.labels.as_mut().unwrap().insert(OWNER_LABEL.into(), "foreign".into());
    assert_ne!(fixture.client.discover(&changed).await.unwrap_err(), absent);
}

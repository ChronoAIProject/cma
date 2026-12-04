use super::cleanup::CleanupObservation;
use super::{fixture::Fixture, *};
use serde_json::{json, Value};

use super::spare_inventory::{CLAIM_UID_LABEL, POOL_LABEL};

const PODS: &str = "/api/v1/namespaces/cma-test/pods";
const MEMBERS: &str = "/apis/agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxes";
const FOREIGN_CONFIG: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn orphan(name: &str, owner_uid: &str, labels: Value) -> Value {
    json!({
        "apiVersion":"v1", "kind":"Pod", "metadata":{
            "name":name,"namespace":"cma-test","uid":format!("pod-{owner_uid}"),"labels":labels,
            "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
                "name":name,"uid":owner_uid,"controller":true}]
        }
    })
}

#[tokio::test]
async fn cleanup_checks_fifty_two_unrelated_pods_with_one_fresh_member_list() {
    let fixture = Fixture::new().await;
    let original = NativePoolCleanup {
        request: tests::request(
            fixture
                .client
                .configure(&tests::spec(), 0)
                .await
                .unwrap()
                .binding,
        ),
        claim: None,
        members: vec![],
    };
    let foreign_name = format!("{}-spare", model::pool_name(FOREIGN_CONFIG));
    {
        let mut state = fixture.state.lock().unwrap();
        for i in 0..52 {
            let name = if i == 51 {
                foreign_name.clone()
            } else {
                format!("other-{i}")
            };
            let uid = format!("uid-{i}");
            let labels =
                json!({OWNER_LABEL:"other-control-plane","cma/pool-config":FOREIGN_CONFIG});
            state
                .rows
                .insert(format!("{PODS}/{name}"), orphan(&name, &uid, labels));
            state.rows.insert(format!("{MEMBERS}/{name}"), json!({
                "apiVersion":"agents.x-k8s.io/v1beta1", "kind":"Sandbox", "metadata":{"name":name,"namespace":"cma-test","uid":uid}
            }));
        }
        state.calls.clear();
    }
    fixture
        .client
        .observe_cleanup_pods(&original)
        .await
        .and_then(CleanupObservation::require_absence)
        .unwrap();
    let calls = fixture.state.lock().unwrap().calls.clone();
    assert_eq!(
        calls.len(),
        2,
        "one complete Pod list and one complete member list"
    );
    assert!(calls[0].0.ends_with("/pods"));
    assert!(calls[1].0.ends_with("/sandboxes"));
    let path = format!("{MEMBERS}/{foreign_name}");
    let original_member = fixture.state.lock().unwrap().rows[&path].clone();
    fixture.state.lock().unwrap().rows.get_mut(&path).unwrap()["metadata"]["uid"] =
        json!("replacement");
    fixture
        .client
        .observe_cleanup_pods(&original)
        .await
        .and_then(CleanupObservation::require_absence)
        .unwrap();
    fixture.state.lock().unwrap().rows.remove(&path);
    fixture
        .client
        .observe_cleanup_pods(&original)
        .await
        .and_then(CleanupObservation::require_absence)
        .unwrap();
    {
        let mut state = fixture.state.lock().unwrap();
        state.rows.insert(path.clone(), original_member.clone());
        let mut ambiguous = original_member;
        ambiguous["metadata"]["uid"] = json!("second-uid-for-same-name");
        state.rows.insert(format!("{path}-duplicate"), ambiguous);
    }
    assert!(fixture
        .client
        .observe_cleanup_pods(&original)
        .await
        .and_then(CleanupObservation::require_absence)
        .is_err());
}

#[tokio::test]
async fn cleanup_rejects_a_fresh_unrecorded_member_owned_by_the_claim() {
    let fixture = Fixture::new().await;
    let claim = super::home_tests::assigned(&fixture).await;
    let original = NativePoolCleanup {
        request: claim.request.clone(),
        claim: Some(claim.clone()),
        members: vec![],
    };
    {
        let mut state = fixture.state.lock().unwrap();
        state.rows.insert("/api/v1/namespaces/cma-test/pods/unrecorded".into(), json!({
        "apiVersion":"v1", "kind":"Pod", "metadata":{"name":"unrecorded","namespace":"cma-test","uid":"pod-unrecorded",
        "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox","name":"late-member","uid":"late-uid"}]}
    }));
        state.rows.insert("/apis/agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxes/late-member".into(), json!({
        "apiVersion":"agents.x-k8s.io/v1beta1", "kind":"Sandbox", "metadata":{"name":"late-member","namespace":"cma-test","uid":"late-uid",
        "ownerReferences":[{"apiVersion":API_VERSION,"kind":"SandboxClaim","name":claim.name,"uid":claim.uid}]}
    }));
    }
    assert!(fixture
        .client
        .observe_cleanup_pods(&original)
        .await
        .and_then(CleanupObservation::require_absence)
        .is_err());
}

#[tokio::test]
async fn cleanup_succeeds_with_foreign_pool_and_foreign_cold_claim_orphans() {
    let fixture = Fixture::new().await;
    let claim = super::home_tests::assigned(&fixture).await;
    let plan = fixture
        .client
        .plan_cleanup(&NativePoolCleanup {
            request: claim.request.clone(),
            claim: Some(claim),
            members: vec![],
        })
        .await
        .unwrap();
    let pool_member = format!("{}-spare", model::pool_name(FOREIGN_CONFIG));
    let cold_member = format!("cma-claim-{}", "b".repeat(48));
    let pool_path = format!("{PODS}/{pool_member}");
    let claim_path = format!("{PODS}/{cold_member}");
    {
        let mut state = fixture.state.lock().unwrap();
        state.rows.insert(
            pool_path.clone(),
            orphan(
                &pool_member,
                "foreign-pool-uid",
                json!({
                    OWNER_LABEL:"other-control-plane","cma/pool-config":FOREIGN_CONFIG
                }),
            ),
        );
        state.rows.insert(
            claim_path.clone(),
            orphan(
                &cold_member,
                "foreign-cold-uid",
                json!({
                    CLAIM_UID_LABEL:"other-claim-uid"
                }),
            ),
        );
    }

    fixture.client.cleanup(&plan).await.unwrap();
    let state = fixture.state.lock().unwrap();
    assert!(state.rows.contains_key(&pool_path));
    assert!(state.rows.contains_key(&claim_path));
    assert!(!state.rows.contains_key(super::home_tests::VOLUME));
}

#[tokio::test]
async fn cleanup_blocks_orphans_with_matching_or_ambiguous_evidence() {
    let fixture = Fixture::new().await;
    let claim = super::home_tests::assigned(&fixture).await;
    let original = NativePoolCleanup {
        request: claim.request.clone(),
        claim: Some(claim.clone()),
        members: vec![NativePoolMember {
            name: "previous-member".into(),
            uid: "previous-uid".into(),
            pvc_uid: None,
        }],
    };
    let pool = &claim.request.pool;
    let same_pool = format!("{}-late1", pool.name);
    let foreign_pool = format!("{}-spare", model::pool_name(FOREIGN_CONFIG));
    let foreign_labels =
        json!({OWNER_LABEL:"other-control-plane","cma/pool-config":FOREIGN_CONFIG});
    let current_config = &pool.config_sha256[..52];
    let mut multiple_owners = orphan(&foreign_pool, "foreign-uid", foreign_labels.clone());
    multiple_owners["metadata"]["ownerReferences"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "apiVersion":"v1","kind":"ConfigMap","name":"other","uid":"other-uid"
        }));
    for (case, pod) in [
        (
            "late member with no labels",
            orphan(&same_pool, "late-uid", json!({})),
        ),
        (
            "late member with stale labels",
            orphan(&same_pool, "late-uid", foreign_labels.clone()),
        ),
        (
            "foreign control-plane label with matching pool",
            orphan(
                &same_pool,
                "late-uid",
                json!({OWNER_LABEL:"other-control-plane","cma/pool-config":current_config}),
            ),
        ),
        (
            "foreign name with matching claim UID",
            orphan(
                &foreign_pool,
                "late-uid",
                json!({
                    "cma/pool-config":FOREIGN_CONFIG, CLAIM_UID_LABEL:claim.uid
                }),
            ),
        ),
        (
            "foreign name with recorded member UID",
            orphan(&foreign_pool, "previous-uid", foreign_labels),
        ),
        (
            "recorded member name with replaced UID",
            orphan("previous-member", "replacement-uid", json!({})),
        ),
        (
            "claim-named cold member without labels",
            orphan(&claim.name, "cold-uid", json!({})),
        ),
        (
            "arbitrary name with a foreign claim label",
            orphan(
                "unknown-member",
                "unknown-uid",
                json!({CLAIM_UID_LABEL:"other-claim-uid"}),
            ),
        ),
        ("foreign pool with multiple owners", multiple_owners),
    ] {
        let path = format!("{PODS}/{}", pod["metadata"]["name"].as_str().unwrap());
        fixture.state.lock().unwrap().rows.insert(path.clone(), pod);
        assert!(
            fixture
                .client
                .observe_cleanup_pods(&original)
                .await
                .and_then(CleanupObservation::require_absence)
                .is_err(),
            "{case}"
        );
        fixture.state.lock().unwrap().rows.remove(&path);
    }

    // The Claim name is still available from the durable allocation request
    // when its Create receipt never arrived.
    let unrecorded = NativePoolCleanup {
        request: original.request,
        claim: None,
        members: vec![],
    };
    let path = format!("{PODS}/{}", claim.name);
    fixture
        .state
        .lock()
        .unwrap()
        .rows
        .insert(path, orphan(&claim.name, "cold-uid", json!({})));
    assert!(fixture
        .client
        .observe_cleanup_pods(&unrecorded)
        .await
        .and_then(CleanupObservation::require_absence)
        .is_err());
}

#[tokio::test]
async fn cleanup_waits_for_a_late_pool_pod_without_a_sandbox_owner_reference() {
    let fixture = Fixture::new().await;
    let claim = super::home_tests::assigned(&fixture).await;
    let pool = &claim.request.pool;
    let original = NativePoolCleanup {
        request: claim.request.clone(),
        claim: Some(claim.clone()),
        members: vec![],
    };
    let pool_member = format!("{}-late1", pool.name);
    let pool_labels = json!({"cma/pool-config":&pool.config_sha256[..52]});
    for (name, labels) in [
        (pool_member.as_str(), pool_labels.clone()),
        (pool_member.as_str(), json!({})),
        ("renamed-late-pod", pool_labels),
        ("renamed-late-pod", json!({POOL_LABEL:pool.name})),
    ] {
        let mut pod = orphan(name, "late-uid", labels);
        pod["metadata"]
            .as_object_mut()
            .unwrap()
            .remove("ownerReferences");
        let path = format!("{PODS}/{name}");
        fixture.state.lock().unwrap().rows.insert(path.clone(), pod);
        let result = fixture
            .client
            .observe_cleanup_pods(&original)
            .await
            .and_then(CleanupObservation::require_absence);
        assert!(
            matches!(
                result,
                Err(crate::AdapterError::Unavailable(message))
                    if message == "native Pod parent finality remains uncertain"
            ),
            "{name} unexpectedly cleared finality"
        );
        fixture.state.lock().unwrap().rows.remove(&path);
    }
}

#[tokio::test]
async fn cleanup_keeps_the_pvc_while_claim_or_pool_evidence_is_unresolved() {
    let fixture = Fixture::new().await;
    let claim = super::home_tests::assigned(&fixture).await;
    let plan = fixture
        .client
        .plan_cleanup(&NativePoolCleanup {
            request: claim.request.clone(),
            claim: Some(claim.clone()),
            members: vec![],
        })
        .await
        .unwrap();
    let pod_name = "unrecorded-claim-pod";
    let pod_path = format!("{PODS}/{pod_name}");
    for (name, uid) in [
        ("unexpected-claim-name", claim.uid.as_str()),
        (claim.name.as_str(), "replacement-claim-uid"),
    ] {
        let mut pod = orphan(pod_name, "unrecorded-uid", json!({}));
        pod["metadata"]["ownerReferences"] = json!([{
            "apiVersion":API_VERSION,"kind":"SandboxClaim","name":name,"uid":uid,"controller":true
        }]);
        fixture
            .state
            .lock()
            .unwrap()
            .rows
            .insert(pod_path.clone(), pod);
        assert!(matches!(
            fixture.client.cleanup(&plan).await,
            Err(crate::AdapterError::Unavailable(message)) if message == "native member Pods remain present"
        ));
        assert!(fixture
            .state
            .lock()
            .unwrap()
            .rows
            .contains_key(super::home_tests::VOLUME));
    }
    // A lost Claim create receipt still leaves its deterministic name.
    let unrecorded = NativePoolCleanup {
        request: claim.request.clone(),
        claim: None,
        members: vec![],
    };
    assert!(fixture
        .client
        .observe_cleanup_pods(&unrecorded)
        .await
        .and_then(CleanupObservation::require_absence)
        .is_err());
    fixture.state.lock().unwrap().rows.remove(&pod_path);

    let foreign_pool = model::pool_name(FOREIGN_CONFIG);
    let foreign_member = format!("{foreign_pool}-spare");
    let foreign_path = format!("{PODS}/{foreign_member}");
    let foreign = orphan(
        &foreign_member,
        "foreign-uid",
        json!({
            OWNER_LABEL:"other-control-plane","cma/pool-config":FOREIGN_CONFIG,POOL_LABEL:foreign_pool
        }),
    );
    for conflicting in [
        (
            "annotations",
            json!({"fixture/pool-uid":claim.request.pool.uid}),
        ),
        (
            "labels",
            json!({
                OWNER_LABEL:"other-control-plane","cma/pool-config":FOREIGN_CONFIG,
                POOL_LABEL:claim.request.pool.name
            }),
        ),
    ] {
        let (field, value) = conflicting;
        let mut pod = foreign.clone();
        pod["metadata"][field] = value;
        fixture
            .state
            .lock()
            .unwrap()
            .rows
            .insert(foreign_path.clone(), pod);
        assert!(
            matches!(
                fixture.client.cleanup(&plan).await,
                Err(crate::AdapterError::Unavailable(message)) if message == "native Pod parent finality remains uncertain"
            ),
            "{field}"
        );
        assert!(fixture
            .state
            .lock()
            .unwrap()
            .rows
            .contains_key(super::home_tests::VOLUME));
    }
    fixture
        .state
        .lock()
        .unwrap()
        .rows
        .insert(foreign_path.clone(), foreign);
    fixture.client.cleanup(&plan).await.unwrap();
    let state = fixture.state.lock().unwrap();
    assert!(!state.rows.contains_key(super::home_tests::VOLUME));
    assert!(state.rows.contains_key(&foreign_path));
}

#[tokio::test]
async fn cleanup_requires_current_pod_inventory_before_deleting_pvc() {
    use super::home_tests::{assigned, VOLUME};

    let fixture = Fixture::new().await;
    let claim = assigned(&fixture).await;
    let planned = fixture
        .client
        .plan_cleanup(&NativePoolCleanup {
            request: claim.request.clone(),
            claim: Some(claim),
            members: Vec::new(),
        })
        .await
        .unwrap();
    fixture.state.lock().unwrap().read_replies.push_back((
        PODS.into(),
        200,
        json!({"apiVersion": "v1", "kind": "PodList", "metadata": {"resourceVersion": "0"},
            "items": []}),
    ));
    let delete_volume = format!("DELETE {VOLUME}");
    assert!(matches!(
        fixture.client.cleanup(&planned).await,
        Err(crate::AdapterError::Unavailable(message))
            if message == "native cleanup Pod inventory has no current version"
    ));
    {
        let state = fixture.state.lock().unwrap();
        assert!(state.read_replies.is_empty());
        assert!(state.rows.contains_key(VOLUME));
        assert!(!state.calls.iter().any(|(call, _)| call == &delete_volume));
    }

    fixture.client.cleanup(&planned).await.unwrap();
    let state = fixture.state.lock().unwrap();
    assert!(!state.rows.contains_key(VOLUME));
    assert_eq!(
        state
            .calls
            .iter()
            .filter(|(call, _)| call == &delete_volume)
            .count(),
        1
    );
}

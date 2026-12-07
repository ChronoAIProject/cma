use super::cleanup::CleanupObservation;
use super::{fixture::Fixture, *};
use serde_json::{json, Value};

use super::association::{CLAIM_UID_LABEL, POOL_LABEL};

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
async fn cleanup_ignores_fifty_two_unrelated_pods_with_direct_get_only() {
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
    assert_eq!(calls.len(), 1, "one direct Pod GET and zero LISTs");
    assert!(calls[0].0.contains(&format!("{PODS}/cma-claim-")));
    assert!(!calls
        .iter()
        .any(|(c, _)| c.ends_with("/pods") || c.ends_with("/sandboxes")));
}

#[tokio::test]
async fn cleanup_rejects_a_lingering_member_pod_owned_by_the_claim() {
    let fixture = Fixture::new().await;
    let claim = super::home_tests::assigned(&fixture).await;
    let original = NativePoolCleanup {
        request: claim.request.clone(),
        claim: Some(claim.clone()),
        members: vec![],
    };
    {
        let mut state = fixture.state.lock().unwrap();
        state.rows.insert(format!("{PODS}/{}", claim.name), json!({
        "apiVersion":"v1", "kind":"Pod", "metadata":{"name":claim.name,"namespace":"cma-test","uid":"pod-unrecorded",
        "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox","name":claim.name,"uid":"late-uid"}]}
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
async fn cleanup_blocks_candidate_pods_regardless_of_labels_or_replaced_uid() {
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
    for (case, pod) in [
        (
            "recorded member name with replaced UID",
            orphan("previous-member", "replacement-uid", json!({})),
        ),
        (
            "assigned warm member without labels",
            orphan("warm-member", "warm-uid", json!({})),
        ),
        (
            "claim-named cold member without labels",
            orphan(&claim.name, "cold-uid", json!({})),
        ),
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
async fn cleanup_waits_for_candidate_pod_without_owner_reference() {
    let fixture = Fixture::new().await;
    let claim = super::home_tests::assigned(&fixture).await;
    let pool = &claim.request.pool;
    let original = NativePoolCleanup {
        request: claim.request.clone(),
        claim: Some(claim.clone()),
        members: vec![],
    };
    let pool_labels = json!({"cma/pool-config":&pool.config_sha256[..52]});
    for (name, labels) in [
        ("warm-member", pool_labels),
        ("warm-member", json!({})),
        (claim.name.as_str(), json!({POOL_LABEL:pool.name})),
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
                    if message == "native member Pods remain present"
            ),
            "{name} unexpectedly cleared finality"
        );
        fixture.state.lock().unwrap().rows.remove(&path);
    }
}

#[tokio::test]
async fn cleanup_keeps_the_pvc_while_candidate_pod_is_present() {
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
    let pod_path = format!("{PODS}/{}", claim.name);
    for (name, uid) in [
        ("unexpected-claim-name", claim.uid.as_str()),
        (claim.name.as_str(), "replacement-claim-uid"),
    ] {
        let mut pod = orphan(&claim.name, "unrecorded-uid", json!({}));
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

    fixture.client.cleanup(&plan).await.unwrap();
    let state = fixture.state.lock().unwrap();
    assert!(!state.rows.contains_key(super::home_tests::VOLUME));
}

#[tokio::test]
async fn cleanup_requires_successful_pod_read_before_deleting_pvc() {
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
        format!("{PODS}/warm-member"),
        500,
        json!({"apiVersion": "v1", "kind": "Status", "status": "Failure", "code": 500,
            "reason": "InternalError", "message": "synthetic Pod read failure"}),
    ));
    let delete_volume = format!("DELETE {VOLUME}");
    assert!(matches!(
        fixture.client.cleanup(&planned).await,
        Err(crate::AdapterError::Unavailable(_))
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

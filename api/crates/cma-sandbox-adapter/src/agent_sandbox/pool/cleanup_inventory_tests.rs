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
async fn unknown_claim_post_with_fifty_two_unrelated_pods_holds_without_inventory() {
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
    assert!(matches!(
        fixture
            .client
            .observe_cleanup_pods(&original)
            .await
            .unwrap(),
        CleanupObservation::Pending("native Claim creation outcome is unknown")
    ));
    assert!(fixture.state.lock().unwrap().calls.is_empty());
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
async fn retiring_siblings_in_the_same_pool_do_not_block_a_bound_home() {
    let fixture = Fixture::new().await;
    let mut spec = super::tests::spec();
    spec.home.mode = crate::HomeVolumeMode::NativeVctEmptyV1;
    spec.home.template_name.clear();
    spec.home.template_generation.clear();
    let claim = super::home_tests::assigned_spec(&fixture, &spec).await;
    let pool = &claim.request.pool;
    let plan = fixture
        .client
        .plan_cleanup(&NativePoolCleanup {
            request: claim.request.clone(),
            claim: Some(claim.clone()),
            members: vec![],
        })
        .await
        .unwrap();
    assert_eq!(plan.members.len(), 1);
    assert_eq!(claim.sandbox_name.as_ref(), Some(&plan.members[0].name));
    assert!(plan.members[0].pvc_uid.is_some());
    let mut siblings = Vec::new();
    for i in 0..9 {
        let name = format!("{}-test{i}", pool.name);
        let mut pod = orphan(
            &name,
            &format!("sibling-{i}"),
            json!({
                "cma/pool-config": &pool.config_sha256[..52],
                POOL_LABEL: &pool.name,
                "agents.x-k8s.io/sandbox-name-hash": super::super::pods::name_hash(&name),
            }),
        );
        pod["metadata"]["deletionTimestamp"] = json!("2025-01-01T00:00:00Z");
        let path = format!("{PODS}/{name}");
        fixture.state.lock().unwrap().rows.insert(path.clone(), pod);
        siblings.push(path);
    }
    let absent = async |plan: &NativePoolCleanup| {
        fixture
            .client
            .observe_cleanup_pods(plan)
            .await
            .and_then(CleanupObservation::require_absence)
            .is_ok()
    };
    let mut unknown = plan.clone();
    unknown.claim.as_mut().unwrap().sandbox_name = None;
    unknown.members.clear();
    assert!(!absent(&unknown).await);
    let mut no_volume = plan.clone();
    no_volume.members[0].pvc_uid = None;
    assert!(!absent(&no_volume).await);
    fixture
        .client
        .observe_cleanup_pods(&plan)
        .await
        .unwrap()
        .require_absence()
        .unwrap();
    let mut sibling = fixture.state.lock().unwrap().rows[&siblings[0]].clone();
    sibling["metadata"]["ownerReferences"][0]["uid"] = json!(plan.members[0].uid);
    fixture
        .state
        .lock()
        .unwrap()
        .rows
        .insert(siblings[0].clone(), sibling);
    assert!(!absent(&plan).await);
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
    fixture.state.lock().unwrap().watch.push_script(PODS, super::fixture_watch::WatchScript::Events(vec![json!({
        "type":"ERROR", "object":{"apiVersion": "v1", "kind": "Status", "status":"Failure", "code":500, "reason":"InternalError", "message":"synthetic Pod read failure"}
    })]));
    let delete_volume = format!("DELETE {VOLUME}");
    assert!(matches!(
        fixture.client.cleanup(&planned).await,
        Err(crate::AdapterError::Unavailable(_))
    ));
    {
        let state = fixture.state.lock().unwrap();
        assert!(state.watch.scripts[PODS].is_empty());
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

#[tokio::test]
async fn cleanup_waits_for_parent_absence_and_a_complete_pod_watch_before_releasing_storage() {
    use super::fixture_watch::WatchScript;
    use super::home_tests::{assigned, MEMBER, VOLUME};
    use crate::AdapterError;

    let fixture = Fixture::new().await;
    let claim = assigned(&fixture).await;
    let claim_path = format!(
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxclaims/{}",
        claim.name
    );
    let plan = fixture
        .client
        .plan_cleanup(&NativePoolCleanup {
            request: claim.request.clone(),
            claim: Some(claim),
            members: Vec::new(),
        })
        .await
        .unwrap();
    let watch = format!("WATCH {PODS}");
    let storage = format!("GET {VOLUME}");
    let release = format!("DELETE {VOLUME}");
    let delete_claim = format!("DELETE {claim_path}");
    let delete_member = format!("DELETE {MEMBER}");
    let read_foreign = format!("GET {MEMBERS}/foreign-member");
    let foreign_pod = orphan("foreign-member", "foreign-member-uid", json!({}));
    let added = json!({"type": "ADDED", "object": foreign_pod});
    let bookmark = |version: &str, annotations: Value| {
        json!({"type": "BOOKMARK", "object": {"apiVersion": "v1", "kind": "Pod", "metadata": {
            "resourceVersion": version, "annotations": annotations
        }}})
    };
    let marked = json!({"k8s.io/initial-events-end": "true"});
    let end = bookmark("41", marked);
    let parent_failure = json!({"apiVersion": "v1", "kind": "Status", "status": "Failure",
        "reason": "InternalError", "message": "synthetic parent observation failure", "code": 500});
    {
        let mut state = fixture.state.lock().unwrap();
        state.calls.clear();
        for delete in [&delete_claim, &delete_member] {
            state.write_replies.push_back((
                delete.clone(),
                200,
                json!({
                    "apiVersion": "v1", "kind": "Status", "status": "Success"
                }),
            ));
        }
    }
    assert!(matches!(
        fixture.client.cleanup(&plan).await,
        Err(AdapterError::Unavailable(actual)) if actual == "native claim deletion remains pending"
    ));
    {
        let mut state = fixture.state.lock().unwrap();
        assert!(state.rows.contains_key(VOLUME));
        assert!(state
            .calls
            .iter()
            .all(|(call, _)| call != &watch && call != &release));
        state.calls.clear();
    }

    fixture
        .state
        .lock()
        .unwrap()
        .watch
        .push_script(PODS, WatchScript::Events(vec![bookmark("41", json!({}))]));
    assert!(matches!(
        fixture.client.cleanup(&plan).await,
        Err(AdapterError::Unavailable(actual)) if actual == "incomplete initial Pod ownership watch"
    ));
    {
        let state = fixture.state.lock().unwrap();
        let index = |expected: &str| {
            state
                .calls
                .iter()
                .position(|(call, _)| call == expected)
                .unwrap()
        };
        let first_watch = index(&watch);
        assert!(state.calls[first_watch + 1..]
            .iter()
            .all(|(call, _)| call != &storage));
        assert!(state.calls.iter().all(|(call, _)| call != &release));
        assert!(state.rows.contains_key(VOLUME));
        assert!(index(&delete_claim) < index(&delete_member));
        assert!(index(&delete_member) < first_watch);
        for path in [claim_path.as_str(), MEMBER] {
            let get = format!("GET {path}");
            assert!(state.calls[index(&delete_member) + 1..first_watch]
                .iter()
                .any(|(call, _)| call == &get));
        }
    }

    {
        let mut state = fixture.state.lock().unwrap();
        state
            .watch
            .push_script(PODS, WatchScript::Events(vec![added.clone(), end.clone()]));
        state
            .read_replies
            .push_back((format!("{MEMBERS}/foreign-member"), 500, parent_failure));
    }
    assert!(matches!(
        fixture.client.cleanup(&plan).await,
        Err(AdapterError::Unavailable(_))
    ));
    {
        let mut state = fixture.state.lock().unwrap();
        assert_eq!(state.calls.last().unwrap().0, read_foreign);
        assert!(state.calls.iter().all(|(call, _)| call != &release));
        state.rows.insert(
            format!("{MEMBERS}/foreign-member"),
            json!({"apiVersion": "agents.x-k8s.io/v1beta1", "kind": "Sandbox", "metadata": {
                "namespace": "cma-test", "name": "foreign-member", "uid": "foreign-member-uid",
                "ownerReferences": [{"apiVersion": API_VERSION, "kind": "SandboxClaim",
                    "name": "foreign-claim", "uid": "foreign-claim-uid", "controller": true}]
            }}),
        );
        state
            .watch
            .push_script(PODS, WatchScript::Events(vec![added, end]));
    }
    fixture.client.cleanup(&plan).await.unwrap();
    let state = fixture.state.lock().unwrap();
    let last_watch = state
        .calls
        .iter()
        .rposition(|(call, _)| call == &watch)
        .unwrap();
    assert_eq!(
        state.calls[last_watch + 1..]
            .iter()
            .map(|(call, _)| call.as_str())
            .collect::<Vec<_>>(),
        [&read_foreign, &storage, &release, &storage].map(String::as_str),
    );
    assert_eq!(
        state.calls[last_watch + 3].1,
        json!({
            "preconditions": {"uid": "pvc-uid", "resourceVersion": "51"}
        })
    );
    assert!(!state.rows.contains_key(VOLUME));
}

#[tokio::test]
async fn unknown_pod_parent_requires_exact_foreign_uid_and_claim_ancestry() {
    let fixture = Fixture::new().await;
    let mut claim = super::home_tests::assigned(&fixture).await;
    claim.sandbox_name = None;
    let original = NativePoolCleanup {
        request: claim.request.clone(),
        claim: Some(claim.clone()),
        members: vec![],
    };
    let mut pod = orphan("worker-pod", "parent-uid", json!({}));
    pod["metadata"]["ownerReferences"][0]["name"] = json!("unrecorded-parent");
    let key = format!("{MEMBERS}/unrecorded-parent");
    fixture
        .state
        .lock()
        .unwrap()
        .rows
        .insert(format!("{PODS}/worker-pod"), pod);
    for (parent_uid, owner, absent) in [
        (None, "other", false),
        (Some("replaced-uid"), "other", false),
        (Some("parent-uid"), claim.uid.as_str(), false),
        (Some("parent-uid"), "other", true),
    ] {
        if let Some(uid) = parent_uid {
            fixture.state.lock().unwrap().rows.insert(key.clone(),json!({
                "apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox","metadata":{
                    "name":"unrecorded-parent","namespace":"cma-test","uid":uid,
                    "ownerReferences":[{"apiVersion":API_VERSION,"kind":"SandboxClaim","controller":true,"name":"other","uid":owner}]
                }
            }));
        }
        let result = fixture
            .client
            .observe_cleanup_pods(&original)
            .await
            .and_then(CleanupObservation::require_absence);
        assert_eq!(result.is_ok(), absent, "{parent_uid:?} {owner}");
    }
}

#[tokio::test]
async fn cleanup_checks_foreign_parents_concurrently_before_accepting_the_bookmark() {
    let fixture = Fixture::new().await;
    let claim = super::home_tests::assigned(&fixture).await;
    let original = NativePoolCleanup {
        request: claim.request.clone(),
        claim: Some(claim.clone()),
        members: vec![],
    };
    for name in ["first", "second"] {
        let uid = format!("{name}-uid");
        let mut state = fixture.state.lock().unwrap();
        state
            .rows
            .insert(format!("{PODS}/{name}"), orphan(name, &uid, json!({})));
        state.rows.insert(
            format!("{MEMBERS}/{name}"),
            json!({
                "apiVersion": "agents.x-k8s.io/v1beta1", "kind": "Sandbox",
                "metadata": {"namespace":"cma-test", "name":name, "uid":uid,
                    "ownerReferences":[{"apiVersion":API_VERSION, "kind":"SandboxClaim",
                        "name":"foreign-claim", "uid":"foreign-uid", "controller":true}]}
            }),
        );
    }

    // Both parent requests must enter before either reply is released.
    let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(2));
    let backend = fixture.kubernetes.clone();
    let service = tower::service_fn(move |request: http::Request<kube::client::Body>| {
        let backend = backend.clone();
        let barrier = barrier.clone();
        async move {
            if request.uri().path().starts_with(MEMBERS) {
                barrier.wait().await;
            }
            backend.send(request).await
        }
    });
    let client = AgentSandboxPools::new(
        kube::Client::new(service, "cma-test"),
        super::super::tests::config(),
    );
    client
        .observe_cleanup_pods(&original)
        .await
        .unwrap()
        .require_absence()
        .unwrap();

    // The same complete Pod watch cannot clear a member of the original Claim.
    fixture
        .state
        .lock()
        .unwrap()
        .rows
        .get_mut(&format!("{MEMBERS}/second"))
        .unwrap()["metadata"]["ownerReferences"][0]["uid"] = json!(claim.uid);
    assert!(matches!(client.observe_cleanup_pods(&original).await,
        Err(crate::AdapterError::Unavailable(reason)) if reason == "native Pod parent finality remains uncertain"));
}

#[tokio::test]
async fn concurrent_retirements_need_independent_initial_end_bookmarks() {
    let fixture = Fixture::new().await;
    let claim = super::home_tests::assigned(&fixture).await;
    let original = NativePoolCleanup {
        request: claim.request.clone(),
        claim: Some(claim),
        members: vec![],
    };
    fixture
        .state
        .lock()
        .unwrap()
        .watch
        .push_script(PODS, super::fixture_watch::WatchScript::Events(vec![]));
    let (a, b) = tokio::join!(
        fixture.client.observe_cleanup_pods(&original),
        fixture.client.observe_cleanup_pods(&original)
    );
    let outcomes = [a, b].map(|r| r.and_then(CleanupObservation::require_absence));
    assert_eq!(outcomes.iter().filter(|r| r.is_ok()).count(), 1);
    assert_eq!(
        fixture
            .state
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|(call, _)| call == &format!("WATCH {PODS}"))
            .count(),
        2
    );
}

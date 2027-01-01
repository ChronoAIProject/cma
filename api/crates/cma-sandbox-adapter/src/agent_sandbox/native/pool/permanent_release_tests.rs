use super::*;
use serde_json::Value;

const POD: &str = "/api/v1/namespaces/cma-test/pods/warm-member";

async fn release_plan() -> (Fixture, NativePoolCleanup) {
    let fixture = Fixture::new().await;
    let claim = assigned_spec(&fixture, &spec()).await;
    let original = NativePoolCleanup {
        request: claim.request.clone(),
        claim: Some(claim),
        members: Vec::new(),
    };
    let pod = json!({
        "apiVersion": "v1", "kind": "Pod",
        "spec": {
            "terminationGracePeriodSeconds": 30,
            "containers": [{"name": "runtime", "command": [cma_runtime_wire::runtime::DEFAULT_SUPERVISOR_PROGRAM]}]
        },
        "metadata": {
            "name": "warm-member", "namespace": "cma-test",
            "uid": "original-pod", "resourceVersion": "55",
            "ownerReferences": [{"apiVersion": "agents.x-k8s.io/v1beta1", "kind": "Sandbox",
                "name": "warm-member", "uid": "member-uid", "controller": true}]
        }
    });
    fixture.state.lock().unwrap().rows.insert(POD.into(), pod);
    let plan = fixture.client.plan_cleanup(&original).await.unwrap();
    assert_eq!(plan.members.len(), 1);
    {
        let mut state = fixture.state.lock().unwrap();
        let metadata = &mut state.rows.get_mut(POD).unwrap()["metadata"];
        metadata["uid"] = json!("replacement-pod");
        metadata["resourceVersion"] = json!("58");
        state.calls.clear();
    }
    (fixture, plan)
}

fn deletes(fixture: &Fixture) -> Vec<(String, Value)> {
    fixture
        .state
        .lock()
        .unwrap()
        .calls
        .iter()
        .filter(|(call, _)| call.starts_with("DELETE "))
        .cloned()
        .collect()
}

fn pod_reply(fixture: &Fixture, status: u16, reason: &str) {
    let body = json!({"apiVersion":"v1","kind":"Status",
        "status": if status < 400 { "Success" } else { "Failure" },
        "reason": reason, "message":reason, "code":status});
    fixture
        .state
        .lock()
        .unwrap()
        .write_replies
        .push_back((format!("DELETE {POD}"), status, body));
}

async fn assert_pending(fixture: &Fixture, plan: &NativePoolCleanup) {
    assert!(matches!(
        fixture.client.cleanup_permanent_home(plan).await,
        Err(crate::AdapterError::Unavailable(reason)) if reason == "native member Pods remain present"
    ));
    assert!(fixture.state.lock().unwrap().rows.contains_key(VOLUME));
}

#[tokio::test]
async fn permanent_home_release_stops_the_replacement_before_the_claim_and_waits_for_absence() {
    let (fixture, plan) = release_plan().await;
    pod_reply(&fixture, 202, "Accepted");
    assert_pending(&fixture, &plan).await;
    let calls = deletes(&fixture);
    assert_eq!(
        calls[0].0,
        format!("DELETE {POD}"),
        "permanent home release must stop the replacement Pod before deleting its Claim"
    );
    assert_eq!(
        calls[0].1["preconditions"],
        json!({"uid":"replacement-pod","resourceVersion":"58"})
    );
    assert_eq!(calls[0].1["gracePeriodSeconds"], 15);
    assert!(calls[1].0.ends_with(&plan.claim.as_ref().unwrap().name));
    assert_eq!(calls[2].0, format!("DELETE {MEMBER}"));

    {
        let mut state = fixture.state.lock().unwrap();
        let metadata = &mut state.rows.get_mut(POD).unwrap()["metadata"];
        metadata["deletionTimestamp"] = json!("2099-01-01T00:00:00Z");
        metadata["deletionGracePeriodSeconds"] = json!(15);
        state.calls.clear();
    }
    assert_pending(&fixture, &plan).await;
    assert!(
        deletes(&fixture).is_empty(),
        "replay respects the accepted Pod stop"
    );
    fixture.state.lock().unwrap().rows.remove(POD);
    assert!(matches!(fixture.client.cleanup_permanent_home(&plan).await,
        Err(crate::AdapterError::Unavailable(reason)) if reason == "controller-owned PVC garbage collection remains pending"));
    fixture.state.lock().unwrap().rows.remove(VOLUME);
    fixture.client.cleanup_permanent_home(&plan).await.unwrap();
}

#[tokio::test]
async fn permanent_home_release_completes_parent_deletes_when_pod_delete_is_forbidden() {
    let (fixture, plan) = release_plan().await;
    for _attempt in 0..2 {
        fixture.state.lock().unwrap().calls.clear();
        pod_reply(&fixture, 403, "Forbidden");
        assert_pending(&fixture, &plan).await;
        assert_eq!(deletes(&fixture)[0].0, format!("DELETE {POD}"));
        let state = fixture.state.lock().unwrap();
        assert!(!state.rows.contains_key(MEMBER));
        assert!(!state
            .rows
            .keys()
            .any(|path| path.ends_with(&plan.claim.as_ref().unwrap().name)));
    }
    fixture.state.lock().unwrap().rows.remove(POD);
    fixture.state.lock().unwrap().rows.remove(VOLUME);
    fixture.client.cleanup_permanent_home(&plan).await.unwrap();
}

#[tokio::test]
async fn forbidden_optional_read_still_waits_for_observed_pod_absence() {
    let (fixture, plan) = release_plan().await;
    fixture.state.lock().unwrap().read_replies.push_back((
        POD.into(),
        403,
        json!({"apiVersion":"v1","kind":"Status","status":"Failure",
            "reason":"Forbidden","message":"Forbidden","code":403}),
    ));
    assert_pending(&fixture, &plan).await;
    let calls = deletes(&fixture);
    assert!(calls[0].0.ends_with(&plan.claim.as_ref().unwrap().name));
    assert!(calls
        .iter()
        .all(|(path, _)| path != &format!("DELETE {POD}")));
}

#[tokio::test]
async fn permanent_home_release_rechecks_pod_ownership_after_a_delete_conflict() {
    let (fixture, plan) = release_plan().await;
    pod_reply(&fixture, 409, "Conflict");
    assert!(matches!(
        fixture.client.cleanup_permanent_home(&plan).await,
        Err(crate::AdapterError::Unavailable(_))
    ));
    assert_eq!(deletes(&fixture).len(), 1);
    {
        let mut state = fixture.state.lock().unwrap();
        let metadata = &mut state.rows.get_mut(POD).unwrap()["metadata"];
        metadata["ownerReferences"][0]["uid"] = json!("other-sandbox");
        metadata["uid"] = json!("foreign-pod");
        metadata["resourceVersion"] = json!("63");
        state.calls.clear();
    }
    assert_pending(&fixture, &plan).await;
    assert!(deletes(&fixture)
        .iter()
        .all(|(path, _)| path != &format!("DELETE {POD}")));
    assert_eq!(
        fixture.state.lock().unwrap().rows[POD]["metadata"]["uid"],
        "foreign-pod"
    );
}

#[tokio::test]
async fn permanent_release_preserves_custom_shutdown_and_ambiguous_ownership() {
    for kind in [
        "hook",
        "sidecar",
        "grace",
        "owner",
        "runtime",
        "init",
        "init-hook",
        "shared-pid",
        "host-pid",
    ] {
        let (fixture, plan) = release_plan().await;
        {
            let mut state = fixture.state.lock().unwrap();
            let pod = state.rows.get_mut(POD).unwrap();
            match kind {
                "hook" => pod["spec"]["containers"][0]["lifecycle"] = json!({"preStop":{}}),
                "sidecar" => pod["spec"]["containers"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"name":"helper"})),
                "grace" => pod["spec"]["terminationGracePeriodSeconds"] = json!(5),
                "owner" => {
                    let mut extra = pod["metadata"]["ownerReferences"][0].clone();
                    extra["controller"] = json!(false);
                    extra["uid"] = json!("unrelated-member");
                    pod["metadata"]["ownerReferences"]
                        .as_array_mut()
                        .unwrap()
                        .push(extra);
                }
                "runtime" => pod["spec"]["containers"][0]["command"] = json!(["other"]),
                "init" => {
                    pod["spec"]["initContainers"] =
                        json!([{"name":"init", "restartPolicy":"Always"}]);
                }
                "init-hook" => {
                    pod["spec"]["initContainers"] =
                        json!([{"name":"init", "lifecycle":{"preStop":{}}}]);
                }
                "shared-pid" => pod["spec"]["shareProcessNamespace"] = json!(true),
                "host-pid" => pod["spec"]["hostPID"] = json!(true),
                _ => unreachable!(),
            }
        }
        assert_pending(&fixture, &plan).await;
        assert!(deletes(&fixture)
            .iter()
            .all(|(path, _)| path != &format!("DELETE {POD}")));
    }
}

#[tokio::test]
async fn ordinary_cleanup_never_requests_a_shortened_stop() {
    let (fixture, plan) = release_plan().await;
    assert!(fixture.client.cleanup(&plan).await.is_err());
    let calls = deletes(&fixture);
    assert!(calls[0].0.ends_with(&plan.claim.as_ref().unwrap().name));
    assert!(calls
        .iter()
        .all(|(path, _)| path != &format!("DELETE {POD}")));
    assert!(fixture.state.lock().unwrap().rows.contains_key(VOLUME));
}

#[tokio::test]
async fn permanent_home_release_only_shortens_a_terminating_pods_deadline() {
    for (deadline, grace, shorten) in [
        ("2099-01-01T00:00:00Z", 30, true),
        ("2000-01-01T00:00:00Z", 30, false),
        ("2099-01-01T00:00:00Z", 5, false),
    ] {
        let (fixture, plan) = release_plan().await;
        {
            let mut state = fixture.state.lock().unwrap();
            let metadata = &mut state.rows.get_mut(POD).unwrap()["metadata"];
            metadata["deletionTimestamp"] = json!(deadline);
            metadata["deletionGracePeriodSeconds"] = json!(grace);
        }
        pod_reply(&fixture, 202, "Accepted");
        assert_pending(&fixture, &plan).await;
        let calls = deletes(&fixture);
        let options = calls
            .iter()
            .find(|(path, _)| path == &format!("DELETE {POD}"));
        assert_eq!(
            options.and_then(|(_, body)| body["gracePeriodSeconds"].as_u64()),
            shorten.then_some(15)
        );
    }
}

use super::super::runtime_tests::{client, request};
use super::*;
use crate::{AdapterError, HomeVolumeAttachment, RuntimeHandle};
use std::{sync::atomic::Ordering, time::Duration};

async fn bound(
    native: bool,
) -> (
    Fixture,
    HomeVolumeAttachment,
    crate::provider_model::ProviderSandboxRequest,
    RuntimeHandle,
) {
    let fixture = Fixture::new().await;
    let policy = if native {
        spec()
    } else {
        super::super::tests::spec()
    };
    let claim = assigned_spec(&fixture, &policy).await;
    let home = adopted(&fixture, &claim).await;
    let request = request(&home, 1);
    let handle = client(&fixture, false)
        .admit_pool_runtime(&claim, &home, &request)
        .await
        .unwrap();
    fixture.state.lock().unwrap().calls.clear();
    (fixture, home, request, handle)
}

#[tokio::test]
async fn retirement_receiver_rejects_absent_runtime_before_reading_home_or_pod() {
    let (fixture, home, request, handle) = bound(true).await;
    fixture.state.lock().unwrap().rows.remove(MEMBER);
    let runtime = client(&fixture, false);
    assert!(matches!(
        runtime.retirement_receiver(&handle, &request, &home).await,
        Err(AdapterError::Unavailable(detail)) if detail == "retirement runtime is absent"
    ));
    let state = fixture.state.lock().unwrap();
    assert_eq!(state.calls.len(), 1);
    assert_eq!(state.calls[0].0, format!("GET {MEMBER}"));
}

#[tokio::test]
async fn verified_retirement_requires_suspension_and_absence_of_unlabeled_owned_pods() {
    let (fixture, home, request, handle) = bound(true).await;
    let client = client(&fixture, false);
    assert!(client
        .retire_suspended(&handle, &request, &home)
        .await
        .is_err());
    {
        let state = fixture.state.lock().unwrap();
        assert!(!state
            .calls
            .iter()
            .any(|(call, _)| call.starts_with("DELETE ")));
    }
    client.suspend(&handle, &request).await.unwrap();
    let pod = "/api/v1/namespaces/cma-test/pods/warm-member";
    fixture.state.lock().unwrap().rows.insert(
        pod.into(),
        json!({
            "apiVersion":"v1", "kind":"Pod", "metadata":{
                "name":"warm-member", "namespace":"cma-test", "uid":"original-pod",
                "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
                    "name":"warm-member","uid":"member-uid","controller":true}]
            },
            "status":{"phase":"Running"}
        }),
    );
    assert!(tokio::time::timeout(
        Duration::from_millis(100),
        client.verify_retirement_suspension(&handle, &request)
    )
    .await
    .is_err());
    assert!(matches!(
        client.retire_suspended(&handle, &request, &home).await,
        Err(AdapterError::Unavailable(reason)) if reason == "native member Pods remain present"
    ));
    {
        let mut state = fixture.state.lock().unwrap();
        assert!(!state
            .calls
            .iter()
            .any(|(call, _)| call.starts_with("DELETE ")));
        state.rows.remove(pod).unwrap();
    }
    client
        .verify_retirement_suspension(&handle, &request)
        .await
        .unwrap();
    client
        .retire_suspended(&handle, &request, &home)
        .await
        .unwrap();
    let state = fixture.state.lock().unwrap();
    let (_, delete) = state
        .calls
        .iter()
        .find(|(call, _)| call == &format!("DELETE {MEMBER}"))
        .unwrap();
    assert_eq!(delete["preconditions"]["uid"], "member-uid");
    assert!(delete["preconditions"]["resourceVersion"].is_string());
    assert_eq!(delete["propagationPolicy"], "Foreground");
}

#[tokio::test]
async fn verified_retirement_retries_lost_deletion_without_reconstructing_a_receipt() {
    for native in [false, true] {
        for lost in [false, true] {
            let (fixture, home, request, handle) = bound(native).await;
            if lost {
                fixture
                    .state
                    .lock()
                    .unwrap()
                    .lose
                    .push(format!("DELETE {MEMBER}"));
                assert!(client(&fixture, false)
                    .retire_verified(&handle, &request, &home, None)
                    .await
                    .is_err());
            }
            client(&fixture, false)
                .retire_verified(&handle, &request, &home, None)
                .await
                .unwrap();
            if native {
                {
                    let mut state = fixture.state.lock().unwrap();
                    let pvc = state.rows.get_mut(VOLUME).unwrap()["metadata"]
                        .as_object_mut()
                        .unwrap();
                    pvc.remove("labels");
                    pvc.remove("ownerReferences");
                }
                assert!(matches!(
                    client(&fixture, false).verify_retired(&handle, &home).await,
                    Err(AdapterError::Unavailable(reason)) if reason == "native retirement PVCs remain present"
                ));
                fixture.state.lock().unwrap().rows.remove(VOLUME).unwrap();
            }
            client(&fixture, false)
                .verify_retired(&handle, &home)
                .await
                .unwrap();
            // Restart after deletion, before aggregate settlement: exact proof is repeatable.
            client(&fixture, false)
                .retire_verified(&handle, &request, &home, None)
                .await
                .unwrap();
            client(&fixture, false)
                .verify_retired(&handle, &home)
                .await
                .unwrap();
            let state = fixture.state.lock().unwrap();
            assert!(!state.rows.contains_key(MEMBER));
            assert_eq!(state.rows.contains_key(VOLUME), !native);
            let deletes: Vec<_> = state
                .calls
                .iter()
                .filter(|(c, _)| c.starts_with("DELETE "))
                .collect();
            assert_eq!(deletes.len(), 2);
            assert!(deletes[0].0.contains("sandboxclaims/"));
            assert_eq!(deletes[1].0, format!("DELETE {MEMBER}"));
            assert_eq!(deletes[1].1["preconditions"]["uid"], "member-uid");
            assert!(deletes[1].1["preconditions"]["resourceVersion"].is_string());
            assert_eq!(deletes[1].1["propagationPolicy"], "Foreground");
            assert!(deletes[1].1.get("gracePeriodSeconds").is_none());
        }
    }
}

#[tokio::test]
async fn verified_retirement_refuses_changed_authority_without_provider_writes() {
    for native in [false, true] {
        for change in [
            "runtime_uid",
            "home_uid",
            "generation",
            "scope",
            "missing_home",
            "request_home",
            "namespace",
            "provider_denial",
        ] {
            let (fixture, mut home, mut request, handle) = bound(native).await;
            {
                let mut state = fixture.state.lock().unwrap();
                match change {
                    "runtime_uid" => state.rows.get_mut(MEMBER).unwrap()["metadata"]["uid"] = json!("replacement"),
                    "home_uid" => state.rows.get_mut(VOLUME).unwrap()["metadata"]["uid"] = json!("replacement"),
                    "generation" => { request.metadata.insert("cma/runtime-generation".into(), "2".into()); },
                    "scope" => home.request.scope = Some(crate::HomeVolumeScope::from_authority("foreign", &["foreign"]).unwrap()),
                    "missing_home" => { state.rows.remove(VOLUME); },
                    "request_home" => { request.metadata.insert("cma/home-identity".into(), "changed".into()); },
                    "namespace" => state.rows.get_mut(MEMBER).unwrap()["metadata"]["namespace"] = json!("foreign"),
                    "provider_denial" => state.read_replies.push_back((MEMBER.into(), 403,
                        json!({"kind":"Status","apiVersion":"v1","status":"Failure","reason":"Forbidden","code":403}))),
                    _ => unreachable!(),
                }
            }
            assert!(
                client(&fixture, false)
                    .retire_verified(&handle, &request, &home, None)
                    .await
                    .is_err(),
                "{native}/{change}"
            );
            assert!(
                fixture
                    .state
                    .lock()
                    .unwrap()
                    .calls
                    .iter()
                    .all(|(c, _)| c.starts_with("GET ")),
                "{native}/{change}"
            );
        }
    }
}

#[tokio::test]
async fn fresh_finality_waits_for_owned_pods_regardless_of_tracking_label() {
    let (fixture, home, request, handle) = bound(true).await;
    let runtime = client(&fixture, false);
    runtime
        .retire_verified(&handle, &request, &home, None)
        .await
        .unwrap();
    let path = "/api/v1/namespaces/cma-test/pods/warm-member";
    let tracking = super::super::super::pods::TRACKING_LABEL;
    for labels in [
        json!({}),
        json!({tracking: "changed"}),
        json!({tracking: super::super::super::pods::name_hash("warm-member")}),
    ] {
        fixture.state.lock().unwrap().rows.insert(path.into(), json!({
            "apiVersion":"v1", "kind":"Pod", "metadata":{
                "name":"warm-member", "namespace":"cma-test", "uid":"original-pod",
                "deletionTimestamp":"2026-01-01T00:00:00Z",
                "labels":labels,
                "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox","name":"warm-member","uid":"member-uid","controller":true}]
            }
        }));
        fixture.state.lock().unwrap().calls.clear();
        assert!(tokio::time::timeout(
            Duration::from_millis(80),
            runtime.verify_retired(&handle, &home)
        )
        .await
        .is_err());
        let state = fixture.state.lock().unwrap();
        assert!(state
            .calls
            .iter()
            .any(|(call, _)| call.ends_with("/pods/warm-member")));
        assert!(state.calls.iter().all(|(call, _)| call.starts_with("GET ")));
    }
    fixture.state.lock().unwrap().rows.remove(path);
    fixture.state.lock().unwrap().rows.remove(VOLUME).unwrap();
    runtime.verify_retired(&handle, &home).await.unwrap();
}

#[tokio::test]
async fn restarted_verifier_waits_for_original_pod_after_acknowledged_delete() {
    let (fixture, home, request, handle) = bound(true).await;
    const PODS: &str = "/api/v1/namespaces/cma-test/pods";
    let pod_path = format!("{PODS}/warm-member");
    let original = fixture.state.lock().unwrap().rows[MEMBER].clone();
    fixture.state.lock().unwrap().rows.insert(pod_path.clone(), json!({
        "apiVersion":"v1", "kind":"Pod", "metadata":{
            "name":"warm-member", "namespace":"cma-test", "uid":"original-pod",
            "deletionTimestamp":"2026-01-01T00:00:00Z",
            "labels":{super::super::super::pods::TRACKING_LABEL:super::super::super::pods::name_hash("warm-member")},
            "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox","name":"warm-member","uid":"member-uid","controller":true}]}}));
    let pod_read = format!("GET {pod_path}");
    let acknowledged = fixture.gate(pod_read.clone(), Some(format!("DELETE {MEMBER}")));
    let deadline = Duration::from_secs(5);
    {
        let original_client = client(&fixture, false);
        let retirement = original_client.retire_verified(&handle, &request, &home, None);
        tokio::pin!(retirement);
        // A Pod read after the DELETE shows the client received the acknowledgement.
        tokio::select! {
            result = &mut retirement => panic!("retirement settled before Pod observation: {result:?}"),
            result = tokio::time::timeout(deadline, acknowledged.entered.notified()) => result.unwrap(),
        }
    }
    acknowledged.disconnect.store(true, Ordering::SeqCst);
    acknowledged.release.notify_one();
    let before_restart = {
        let state = fixture.state.lock().unwrap();
        assert!(!state.rows.contains_key(MEMBER));
        assert_eq!(state.rows[&pod_path]["metadata"]["uid"], "original-pod");
        state.calls.len()
    };

    let successor = client(&fixture, false);
    let first_read = fixture.gate(pod_read.clone(), None);
    let repeated_read = fixture.gate(pod_read, None);
    let finality = successor.verify_retired(&handle, &home);
    tokio::pin!(finality);
    for (gate, remove_pod) in [(&first_read, false), (&repeated_read, true)] {
        tokio::select! {
            result = &mut finality => panic!("finality settled with the original Pod present: {result:?}"),
            result = tokio::time::timeout(deadline, gate.entered.notified()) => result.unwrap(),
        }
        if remove_pod {
            let mut state = fixture.state.lock().unwrap();
            state.rows.remove(&pod_path).unwrap();
            state.rows.remove(VOLUME).unwrap();
        }
        gate.release.notify_one();
    }
    tokio::time::timeout(deadline, finality)
        .await
        .unwrap()
        .unwrap();

    let mut replacement = original;
    replacement["metadata"]["uid"] = json!("replacement");
    fixture
        .state
        .lock()
        .unwrap()
        .rows
        .insert(MEMBER.into(), replacement.clone());
    assert!(matches!(
        successor.verify_retired(&handle, &home).await,
        Err(AdapterError::Rejected(_))
    ));
    let state = fixture.state.lock().unwrap();
    assert_eq!(state.rows[MEMBER], replacement);
    assert!(!state.rows.contains_key(VOLUME));
    assert!(state.calls[before_restart..]
        .iter()
        .all(|(call, _)| call.starts_with("GET ")));
}

#[tokio::test]
async fn finality_rejects_replacements_and_incomplete_observations() {
    for change in ["runtime", "claim", "home", "pod_page", "runtime_page"] {
        let (fixture, home, request, handle) = bound(true).await;
        let original = fixture.state.lock().unwrap().rows[MEMBER].clone();
        let origin = home.receipt.native_authority.as_deref().unwrap();
        let claim_path = format!(
            "{}/sandboxclaims/{}",
            super::super::fixture::prefix(),
            origin.claim.name
        );
        let original_claim = fixture.state.lock().unwrap().rows[&claim_path].clone();
        let runtime = client(&fixture, false);
        runtime
            .retire_verified(&handle, &request, &home, None)
            .await
            .unwrap();
        {
            let mut state = fixture.state.lock().unwrap();
            state.calls.clear();
            match change {
                "runtime" => {
                    let mut replacement = original;
                    replacement["metadata"]["uid"] = json!("replacement");
                    state.rows.insert(MEMBER.into(), replacement);
                }
                "claim" => {
                    let mut replacement = original_claim;
                    replacement["metadata"]["uid"] = json!("replacement");
                    state.rows.insert(claim_path, replacement);
                }
                "home" => {
                    state.rows.get_mut(VOLUME).unwrap()["metadata"]["uid"] = json!("replacement");
                }
                "pod_page" | "runtime_page" => {
                    let failed = json!({"apiVersion":"v1","kind":"Status","status":"Failure",
                        "reason":"InternalError","code":500,"message":"synthetic read failure"});
                    state.read_replies.push_back((
                        if change == "pod_page" {
                            "/api/v1/namespaces/cma-test/pods/warm-member"
                        } else {
                            MEMBER
                        }
                        .into(),
                        500,
                        failed,
                    ));
                }
                _ => unreachable!(),
            }
        }
        let result = runtime.verify_retired(&handle, &home).await;
        assert!(
            matches!(
                result,
                Err(AdapterError::Rejected(_) | AdapterError::Unavailable(_))
            ),
            "{change}: {result:?}"
        );
        assert!(fixture
            .state
            .lock()
            .unwrap()
            .calls
            .iter()
            .all(|(c, _)| c.starts_with("GET ")));
    }
}

#[tokio::test]
async fn finality_checks_owned_pod_by_direct_get() {
    let (fixture, home, request, handle) = bound(true).await;
    let runtime = client(&fixture, false);
    runtime
        .retire_verified(&handle, &request, &home, None)
        .await
        .unwrap();

    let pod_path = "/api/v1/namespaces/cma-test/pods/warm-member";
    let pod = json!({
        "apiVersion":"v1", "kind":"Pod", "metadata":{
            "name":"warm-member", "namespace":"cma-test", "uid":"survivor-uid",
            "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
                "name":"warm-member","uid":"member-uid","controller":true}]
        }
    });
    {
        let mut state = fixture.state.lock().unwrap();
        state.calls.clear();
        state.rows.remove(VOLUME).unwrap();
        state.rows.insert(pod_path.into(), pod);
    }

    let first_get = fixture.gate(format!("GET {pod_path}"), None);
    let probe = runtime.verify_retired(&handle, &home);
    tokio::pin!(probe);
    tokio::select! {
        result = &mut probe => panic!("finality resolved before the Pod check: {result:?}"),
        result = tokio::time::timeout(Duration::from_secs(5), first_get.entered.notified()) => result.unwrap(),
    }
    first_get.release.notify_one();
    assert!(tokio::time::timeout(Duration::from_millis(200), &mut probe)
        .await
        .is_err());
    {
        let mut state = fixture.state.lock().unwrap();
        assert!(state.calls.iter().all(|(call, _)| call.starts_with("GET ")));
        assert!(!state.calls.iter().any(|(call, _)| call.ends_with("/pods")));
        state.rows.remove(pod_path);
    }
    tokio::time::timeout(Duration::from_secs(5), probe)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn finality_reads_home_pvc_by_direct_get_and_refuses_label_less_owned_survivor() {
    let (fixture, home, request, handle) = bound(true).await;
    let runtime = client(&fixture, false);
    runtime
        .retire_verified(&handle, &request, &home, None)
        .await
        .unwrap();
    let pvc = json!({
        "apiVersion": "v1",
        "kind": "PersistentVolumeClaim",
        "metadata": {
            "name": "home-warm-member",
            "namespace": "cma-test",
            "uid": "pvc-uid",
            "deletionTimestamp": "2026-01-01T00:00:00Z",
            "ownerReferences": [{
                "apiVersion": "agents.x-k8s.io/v1beta1", "kind": "Sandbox",
                "name": "warm-member", "uid": "member-uid", "controller": true
            }]
        }
    });
    {
        let mut state = fixture.state.lock().unwrap();
        state.rows.insert(VOLUME.into(), pvc);
        state.calls.clear();
        state.list_queries.clear();
    }
    assert!(matches!(
        runtime.verify_retired(&handle, &home).await,
        Err(AdapterError::Unavailable(reason)) if reason == "native retirement PVCs remain present"
    ));
    fixture.state.lock().unwrap().rows.remove(VOLUME).unwrap();
    fixture.state.lock().unwrap().read_replies.push_back((
        VOLUME.into(),
        500,
        json!({"apiVersion":"v1","kind":"Status","status":"Failure",
            "reason":"InternalError","code":500,"message":"synthetic pvc read failure"}),
    ));
    assert!(matches!(
        runtime.verify_retired(&handle, &home).await,
        Err(AdapterError::Unavailable(_))
    ));
    runtime.verify_retired(&handle, &home).await.unwrap();
    let state = fixture.state.lock().unwrap();
    assert!(state.list_queries.is_empty());
    assert!(state
        .calls
        .iter()
        .any(|(call, _)| call == &format!("GET {VOLUME}")));
    assert!(state.calls.iter().all(|(call, _)| call.starts_with("GET ")));
}

#[tokio::test]
async fn unreachable_retirement_tracks_three_probes_and_rejects_replacement_uid() {
    use crate::hosted::{HostedControlTransport, ProviderHostedControlTransport};
    use crate::owner_protocol::{TransportOwner, OWNER_PROTOCOL_VERSION};

    let (fixture, home, request, handle) = bound(true).await;
    let runtime = client(&fixture, true);
    let transport = ProviderHostedControlTransport::for_agent_sandbox(runtime.clone()).unwrap();
    let pods_path = "/api/v1/namespaces/cma-test/pods";
    let pod_path = format!("{pods_path}/warm-member");
    let owner = TransportOwner {
        protocol: OWNER_PROTOCOL_VERSION,
        agent_id: "fixture-agent".into(),
        instance_id: "fixture-manager".into(),
        epoch: 1,
    };
    for status in [
        json!({"phase":"Pending"}),
        json!({"phase":"Running","conditions":[{"type":"Ready","status":"False"}]}),
        json!({"phase":"Running","conditions":[{"type":"Ready","status":"True"}]}),
        json!({
            "phase":"Running", "podIP":"192.0.2.1",
            "conditions":[{"type":"Ready","status":"True"}],
            "containerStatuses":[{"name":"runtime","image":"fixture","imageID":"fixture",
                "ready":false,"restartCount":4,"state":{"waiting":{"reason":"CrashLoopBackOff"}}}]
        }),
    ] {
        {
            let mut state = fixture.state.lock().unwrap();
            state.rows.insert(pod_path.clone(), json!({
                "apiVersion":"v1","kind":"Pod",
                "metadata":{
                    "name":"warm-member","namespace":"cma-test","uid":"original-pod",
                    "labels":{
                        OWNER_LABEL:"cma-test",
                        super::super::super::pods::TRACKING_LABEL:super::super::super::pods::name_hash("warm-member")
                    },
                    "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
                        "name":"warm-member","uid":"member-uid","controller":true}]
                },
                "status":status
            }));
            state.calls.clear();
        }
        let pod = transport
            .probe_retirement_receiver(&handle, &request, &home, &owner, None)
            .await
            .unwrap();
        assert_eq!(
            pod,
            cma_sandbox_contract::runtime_retirement::RetirementReceiverProbe::Unreachable(cma_sandbox_contract::runtime_retirement::RetirementPod::by_uid(
                "original-pod".into()
            ))
        );
        let state = fixture.state.lock().unwrap();
        assert_eq!(
            state
                .calls
                .iter()
                .filter(|(call, _)| call == &format!("GET {pod_path}"))
                .count(),
            6
        );
        assert!(state.calls.iter().all(|(call, _)| call.starts_with("GET ")));
    }

    fixture.state.lock().unwrap().rows.get_mut(MEMBER).unwrap()["spec"]["podTemplate"]["spec"]
        ["serviceAccountName"] = json!("older-runtime-account");
    let original = fixture.state.lock().unwrap().rows[&pod_path].clone();
    let mut replacement = original.clone();
    replacement["metadata"]["uid"] = json!("replacement");
    {
        let mut state = fixture.state.lock().unwrap();
        state.read_replies.extend([
            (pod_path.clone(), 200, original.clone()),
            (pod_path.clone(), 200, original),
            (pod_path.clone(), 200, replacement.clone()),
        ]);
    }
    assert!(transport
        .probe_retirement_receiver(&handle, &request, &home, &owner, None)
        .await
        .is_err());
    fixture
        .state
        .lock()
        .unwrap()
        .rows
        .insert(pod_path.clone(), replacement);
    assert!(runtime
        .retire_verified(
            &handle,
            &request,
            &home,
            Some(&cma_sandbox_contract::runtime_retirement::RetirementPod::by_uid("original-pod".into())),
        )
        .await
        .is_err());
    assert!(fixture
        .state
        .lock()
        .unwrap()
        .calls
        .iter()
        .all(|(call, _)| call.starts_with("GET ")));

    fixture
        .state
        .lock()
        .unwrap()
        .rows
        .get_mut(&pod_path)
        .unwrap()["metadata"]["uid"] = json!("original-pod");
    let cma_sandbox_contract::runtime_retirement::RetirementReceiverProbe::Unreachable(proved) = transport
        .probe_retirement_receiver(&handle, &request, &home, &owner, None)
        .await
        .unwrap()
    else {
        panic!("expected an unreachable retirement receiver");
    };
    assert!(runtime.validate_request(&handle, &request).await.is_err());
    let deleted = fixture.gate(format!("GET {pod_path}"), Some(format!("DELETE {MEMBER}")));
    let retirement = runtime.retire_verified(&handle, &request, &home, Some(&proved));
    tokio::pin!(retirement);
    let deadline = Duration::from_secs(5);
    tokio::select! {
        result = &mut retirement => panic!("provider completed before Pod inventory: {result:?}"),
        result = tokio::time::timeout(deadline, deleted.entered.notified()) => result.unwrap(),
    }
    assert!(tokio::time::timeout(
        Duration::from_millis(80),
        runtime.verify_retired(&handle, &home)
    )
    .await
    .is_err());
    fixture
        .state
        .lock()
        .unwrap()
        .rows
        .remove(&pod_path)
        .unwrap();
    deleted.release.notify_one();
    tokio::time::timeout(deadline, retirement)
        .await
        .unwrap()
        .unwrap();
    assert!(runtime.verify_retired(&handle, &home).await.is_err());
    fixture.state.lock().unwrap().rows.remove(VOLUME).unwrap();
    runtime.verify_retired(&handle, &home).await.unwrap();
    let state = fixture.state.lock().unwrap();
    let (_, deletion) = state
        .calls
        .iter()
        .find(|(call, _)| call == &format!("DELETE {MEMBER}"))
        .unwrap();
    assert_eq!(deletion["preconditions"]["uid"], "member-uid");
    assert!(deletion["preconditions"]["resourceVersion"].is_string());
}

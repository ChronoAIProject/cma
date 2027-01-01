use super::*;
use crate::{RuntimeTransitionAction, RuntimeTransitionPermit};

pub(super) fn retained(
    generation: u64,
    name: Option<&str>,
) -> (crate::provider_model::ProviderSandboxRequest, Value, Value) {
    let mut request = super::super::tests::request();
    request
        .metadata
        .insert("cma/runtime-generation".into(), generation.to_string());
    request
        .env
        .insert("CHRONO_RUNTIME_GENERATION".into(), generation.to_string());
    let allocation = HomeVolumeRequest {
        scope: None,
        volume_id: "home-one".into(),
        sandbox_id: "logical-sandbox".into(),
        policy: HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "standard".into(),
            capacity_gib: 10,
            template_name: "seed".into(),
            template_generation: "one".into(),
        },
    };
    let attachment = crate::HomeVolumeAttachment {
        receipt: crate::HomeVolumeReceipt {
            native_authority: None,
            volume_id: allocation.volume_id.clone(),
            request_sha256: allocation.computed_sha256(),
            storage_reference: "cma-home-test".into(),
            storage_generation: "original-pvc-uid".into(),
        },
        request: allocation.clone(),
    };
    request
        .metadata
        .insert("cma/home-identity".into(), attachment.identity().unwrap());
    let config = super::super::tests::config();
    let client = AgentSandboxClient::new(
        kube::Client::try_from(kube::Config::new("http://127.0.0.1:1".parse().unwrap())).unwrap(),
        config.clone(),
        "fixture",
    )
    .unwrap();
    let name = name
        .map(str::to_owned)
        .unwrap_or_else(|| model::name(&request).unwrap());
    let mut object = serde_json::to_value(
        model::desired_at(&config, &request, &client.control_token(&name), &name).unwrap(),
    )
    .unwrap();
    object["metadata"]["uid"] = json!("original-crd");
    object["metadata"]["resourceVersion"] = json!("7");
    object["metadata"]["generation"] = json!(1);
    let pvc = json!({"apiVersion":"v1","kind":"PersistentVolumeClaim","metadata":{
        "name":"cma-home-test","namespace":"cma-test","uid":"original-pvc-uid",
        "labels":{"cma/home-managed-by":"cma-test"},"annotations":{
            "cma/home-allocation":serde_json::to_string(&allocation).unwrap(),"cma/home-request-sha256":allocation.computed_sha256()}}});
    (request, object, pvc)
}

pub(super) fn runtime(object: &Value) -> RuntimeHandle {
    RuntimeHandle::new(format!(
        "agent-sandbox:{}:original-crd",
        object["metadata"]["name"].as_str().unwrap()
    ))
}

#[tokio::test]
async fn lost_suspend_reply_cannot_suspend_after_fencing_the_running_controller() {
    transition_lost_reply_is_fenced(RuntimeTransitionAction::Suspend).await;
}

#[tokio::test]
async fn lost_resume_reply_cannot_resume_after_fencing_the_old_suspended_generation() {
    transition_lost_reply_is_fenced(RuntimeTransitionAction::Resume).await;
}

async fn transition_lost_reply_is_fenced(action: RuntimeTransitionAction) {
    let (previous, mut original, pvc) = retained(2, None);
    let handle = runtime(&original);
    let name = original["metadata"]["name"].as_str().unwrap();
    let (next, _, _) = retained(3, Some(name));
    let operation_id = "a".repeat(64);
    let marker = "cma/runtime-transition-fence";
    let resuming = action == RuntimeTransitionAction::Resume;
    let mode = if resuming { "Suspended" } else { "Running" };
    original["spec"]["operatingMode"] = json!(mode);
    let mut fenced = original.clone();
    fenced["metadata"]["resourceVersion"] = json!("8");
    fenced["metadata"]["annotations"][marker] = json!(&operation_id);

    let mut replies = vec![(200, pvc.clone()), (200, original.clone())]; // prepare
    replies.push((200, pvc.clone()));
    if resuming {
        replies.extend([
            (200, pvc.clone()),
            (200, original.clone()),
            (404, missing()),
        ]);
    } else {
        replies.push((200, original.clone()));
    }
    replies.extend([
        (0, Value::Null),      // first mutation dispatched, response lost
        (200, original),       // the previous mode and generation still appear current
        (200, fenced.clone()), // provider fence CAS
        (200, fenced.clone()), // repeat the provider fence
        (200, pvc.clone()),
    ]);
    if resuming {
        replies.push((200, pvc));
    }
    replies.push((200, fenced)); // original operation retries after the fence

    let fixture = Fixture::start(replies).await;
    let client = &fixture.client;
    let permit = client
        .prepare_transition(&handle, &previous, &operation_id, action)
        .await
        .unwrap();
    assert_eq!(
        permit,
        RuntimeTransitionPermit {
            runtime: handle.clone(),
            generation: 2,
            controller_uid: "original-crd".into(),
            resource_version: "7".into(),
            operation_id: operation_id.clone(),
            action,
        }
    );
    let dispatch = || async {
        match action {
            RuntimeTransitionAction::Suspend => {
                client
                    .suspend_with_permit(&handle, &previous, &permit)
                    .await
            }
            RuntimeTransitionAction::Resume => {
                client
                    .resume_with_permit(&handle, &previous, &next, None, &permit)
                    .await
            }
        }
    };
    assert!(matches!(
        dispatch().await,
        Err(AdapterError::Unavailable(_))
    ));
    client.fence_transition(&handle, &permit).await.unwrap();
    client.fence_transition(&handle, &permit).await.unwrap();
    assert!(matches!(dispatch().await, Err(AdapterError::Rejected(_))));

    let calls = fixture.calls.lock().unwrap();
    let patches: Vec<_> = calls
        .iter()
        .filter(|(line, _)| line.starts_with("PATCH "))
        .collect();
    let [(_, mutation), (_, fence)] = patches.as_slice() else {
        panic!("expected one transition and one provider fence")
    };
    assert_eq!(mutation["metadata"]["uid"], "original-crd");
    assert_eq!(mutation["metadata"]["resourceVersion"], "7");
    assert_eq!(
        mutation["spec"]["operatingMode"],
        if resuming { "Running" } else { "Suspended" }
    );
    assert_eq!(
        fence,
        &json!({"metadata": {
            "uid": "original-crd", "resourceVersion": "7", "annotations": {marker: operation_id},
        }})
    );
}

#[tokio::test]
async fn suspension_retains_crd_and_pvc_and_waits_for_terminating_pods() {
    let (request, object, pvc) = retained(2, None);
    let handle = runtime(&object);
    let name = object["metadata"]["name"].as_str().unwrap().to_owned();
    let mut suspended = object.clone();
    suspended["spec"]["operatingMode"] = json!("Suspended");
    let pod = json!({"apiVersion":"v1","kind":"Pod","metadata":{"name":name,"deletionTimestamp":"2026-10-13T00:00:00Z","ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox","name":name,"uid":"original-crd"}]}});
    let fixture = Fixture::start_routed(
        vec![(200, pvc)],
        vec![(200, object), (200, suspended.clone()), (200, suspended)],
        vec![(200, pod), (404, missing())],
    );
    fixture.client.suspend(&handle, &request).await.unwrap();
    let calls = fixture.calls.lock().unwrap();
    assert_eq!(calls.len(), 6);
    assert_eq!(calls[2].1["metadata"]["uid"], "original-crd");
    assert_eq!(calls[2].1["metadata"]["resourceVersion"], "7");
    assert_eq!(calls[2].1["spec"], json!({"operatingMode":"Suspended"}));
    assert!(calls
        .iter()
        .any(|(line, _)| line.starts_with("GET ") && line.contains(&format!("/pods/{name}"))));
    assert!(calls
        .iter()
        .all(|(line, _)| !line.contains("labelSelector=") && !line.contains("cma%2Fruntime-name")));
    assert!(calls
        .iter()
        .all(|(line, _)| !line.starts_with("DELETE ") && !line.starts_with("POST ")));
}

#[tokio::test]
async fn suspend_with_permit_patches_sandbox_without_pod_delete() {
    let (request, object, pvc) = retained(2, None);
    let handle = runtime(&object);
    let name = object["metadata"]["name"].as_str().unwrap().to_owned();
    let mut suspended = object.clone();
    suspended["spec"]["operatingMode"] = json!("Suspended");
    let permit = RuntimeTransitionPermit {
        runtime: handle.clone(),
        generation: 2,
        controller_uid: "original-crd".into(),
        resource_version: "7".into(),
        operation_id: "b".repeat(64),
        action: RuntimeTransitionAction::Suspend,
    };
    let fixture = Fixture::start_routed(
        vec![(200, pvc)],
        vec![(200, object), (200, suspended)],
        vec![],
    );
    fixture
        .client
        .suspend_with_permit(&handle, &request, &permit)
        .await
        .unwrap();
    let calls = fixture.calls.lock().unwrap();
    assert_eq!(calls.len(), 3);
    assert!(calls[2].0.starts_with("PATCH "));
    assert!(calls[2].0.contains(&format!("/sandboxes/{name}")));
    assert_eq!(calls[2].1["metadata"]["uid"], "original-crd");
    assert_eq!(calls[2].1["metadata"]["resourceVersion"], "7");
    assert_eq!(calls[2].1["spec"], json!({"operatingMode": "Suspended"}));
    assert!(calls
        .iter()
        .all(|(line, _)| !line.starts_with("DELETE ") && !line.contains("/pods/")));
}

#[tokio::test]
async fn suspend_refuses_invalid_permit_identity_or_stale_version_before_write() {
    let (request, object, pvc) = retained(2, None);
    let handle = runtime(&object);
    let admitted = RuntimeTransitionPermit {
        runtime: handle.clone(),
        generation: 2,
        controller_uid: "original-crd".into(),
        resource_version: "7".into(),
        operation_id: "b".repeat(64),
        action: RuntimeTransitionAction::Suspend,
    };
    for permit in [
        RuntimeTransitionPermit {
            runtime: RuntimeHandle("foreign".into()),
            ..admitted.clone()
        },
        RuntimeTransitionPermit {
            controller_uid: "foreign-crd".into(),
            ..admitted.clone()
        },
        RuntimeTransitionPermit {
            generation: 0,
            ..admitted.clone()
        },
        RuntimeTransitionPermit {
            resource_version: String::new(),
            ..admitted.clone()
        },
        RuntimeTransitionPermit {
            operation_id: "invalid".into(),
            ..admitted.clone()
        },
    ] {
        let fixture = Fixture::start_routed(vec![], vec![], vec![]);
        assert!(matches!(
            fixture.client.suspend_with_permit(&handle, &request, &permit).await,
            Err(AdapterError::Rejected(reason)) if reason == "runtime transition permit has invalid provider identity"
        ));
        assert!(fixture.calls.lock().unwrap().is_empty());
    }

    let changed = RuntimeTransitionPermit {
        resource_version: "8".into(),
        ..admitted
    };
    let fixture = Fixture::start_routed(vec![(200, pvc)], vec![(200, object)], vec![]);
    assert!(matches!(
        fixture.client.suspend_with_permit(&handle, &request, &changed).await,
        Err(AdapterError::Rejected(reason)) if reason == "admitted runtime transition version is no longer current"
    ));
    let calls = fixture.calls.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert!(calls.iter().all(|(line, _)| line.starts_with("GET ")));
}

#[tokio::test(start_paused = true)]
async fn wait_suspended_polls_only_pod_while_terminating_then_reconfirms_sandbox() {
    let (request, object, pvc) = retained(2, None);
    let handle = runtime(&object);
    let name = object["metadata"]["name"].as_str().unwrap().to_owned();
    let mut suspended = object.clone();
    suspended["spec"]["operatingMode"] = json!("Suspended");
    let terminating_pod = json!({
        "apiVersion": "v1",
        "kind": "Pod",
        "metadata": {
            "name": name,
            "deletionTimestamp": "2026-10-13T00:00:00Z",
            "ownerReferences": [{
                "apiVersion": "agents.x-k8s.io/v1beta1",
                "kind": "Sandbox",
                "name": name,
                "uid": "original-crd",
            }],
        },
    });
    // 5 terminating pod polls (< 5s total) followed by 404:
    // suspend issues 0 intermediate GET sandboxes, then 1 final confirmation GET after 404.
    let fixture = Fixture::start_routed(
        vec![(200, pvc.clone())],
        vec![
            (200, object.clone()),
            (200, suspended.clone()),
            (200, suspended.clone()),
        ],
        vec![
            (200, terminating_pod.clone()),
            (200, terminating_pod.clone()),
            (200, terminating_pod.clone()),
            (200, terminating_pod.clone()),
            (200, terminating_pod.clone()),
            (404, missing()),
        ],
    );
    fixture.client.suspend(&handle, &request).await.unwrap();
    let calls = fixture.calls.lock().unwrap();
    let sandbox_gets: Vec<_> = calls
        .iter()
        .filter(|(line, _)| line.starts_with("GET ") && line.contains("/sandboxes/"))
        .collect();
    let pod_gets: Vec<_> = calls
        .iter()
        .filter(|(line, _)| line.starts_with("GET ") && line.contains("/pods/"))
        .collect();
    // 1 initial GET in suspend_inner + 1 final confirmation GET after pod 404.
    assert_eq!(sandbox_gets.len(), 2);
    assert_eq!(pod_gets.len(), 6);
    assert!(calls.last().unwrap().0.contains("/sandboxes/"));
    drop(calls);

    // Final confirmation after pod 404 catches mid-wait Sandbox drift or absence.
    for (final_status, final_body, expect_drift) in
        [(200, object.clone(), true), (404, missing(), false)]
    {
        let fixture = Fixture::start_routed(
            vec![(200, pvc.clone())],
            vec![
                (200, object.clone()),
                (200, suspended.clone()),
                (final_status, final_body),
            ],
            vec![
                (200, terminating_pod.clone()),
                (200, terminating_pod.clone()),
                (404, missing()),
            ],
        );
        let result = fixture.client.suspend(&handle, &request).await;
        if expect_drift {
            assert!(matches!(
                result,
                Err(AdapterError::AdmittedSandboxSpecDrift)
            ));
        } else {
            assert!(matches!(result, Err(AdapterError::Unavailable(_))));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn wait_suspended_rechecks_sandbox_after_five_seconds_when_pod_lingers() {
    let (request, object, pvc) = retained(2, None);
    let handle = runtime(&object);
    let name = object["metadata"]["name"].as_str().unwrap().to_owned();
    let mut suspended = object.clone();
    suspended["spec"]["operatingMode"] = json!("Suspended");
    let terminating_pod = json!({
        "apiVersion": "v1",
        "kind": "Pod",
        "metadata": {
            "name": name,
            "deletionTimestamp": "2026-10-13T00:00:00Z",
            "ownerReferences": [{
                "apiVersion": "agents.x-k8s.io/v1beta1",
                "kind": "Sandbox",
                "name": name,
                "uid": "original-crd",
            }],
        },
    });
    // 250 * 20ms = 5s; on the poll at >= 5s the periodic Sandbox recheck detects drift
    // back to Running and aborts immediately instead of waiting for the 120s timeout.
    let pod_replies = vec![(200, terminating_pod); 260];
    let fixture = Fixture::start_routed(
        vec![(200, pvc)],
        vec![(200, object.clone()), (200, suspended), (200, object)],
        pod_replies,
    );
    let started = tokio::time::Instant::now();
    let result = fixture.client.suspend(&handle, &request).await;
    assert!(matches!(
        result,
        Err(AdapterError::AdmittedSandboxSpecDrift)
    ));
    assert!(
        started.elapsed() >= std::time::Duration::from_secs(5)
            && started.elapsed() < std::time::Duration::from_secs(6),
        "elapsed={:?}",
        started.elapsed()
    );
    let calls = fixture.calls.lock().unwrap();
    let sandbox_gets = calls
        .iter()
        .filter(|(line, _)| line.starts_with("GET ") && line.contains("/sandboxes/"))
        .count();
    // 1 initial GET before PATCH + 1 periodic recheck at 5s (zero during 0..5s).
    assert_eq!(sandbox_gets, 2);
}

#[tokio::test]
async fn resume_reuses_original_name_uid_and_pvc_with_a_new_generation() {
    let (previous, mut old, pvc) = retained(2, None);
    let handle = runtime(&old);
    let name = old["metadata"]["name"].as_str().unwrap().to_owned();
    let (next, mut resumed, _) = retained(3, Some(&name));
    old["spec"]["operatingMode"] = json!("Suspended");
    resumed["metadata"]["resourceVersion"] = json!("8");
    let fixture = Fixture::start(vec![
        (200, pvc.clone()),
        (200, pvc.clone()),
        (200, old),
        (404, missing()),
        (0, Value::Null),
        // Lost acknowledgement / restarted controller replay observes the same next identity.
        (200, pvc.clone()),
        (200, pvc),
        (200, resumed),
    ])
    .await;
    assert!(matches!(
        fixture.client.resume(&handle, &previous, &next).await,
        Err(AdapterError::Unavailable(_))
    ));
    fixture
        .client
        .resume(&handle, &previous, &next)
        .await
        .unwrap();
    let calls = fixture.calls.lock().unwrap();
    let patches: Vec<_> = calls
        .iter()
        .filter(|(line, _)| line.starts_with("PATCH "))
        .collect();
    assert_eq!(patches.len(), 1);
    let (line, patch) = patches[0];
    assert!(line.contains(&name));
    assert_eq!(patch["metadata"]["uid"], "original-crd");
    assert_eq!(
        patch["metadata"]["annotations"]["cma/runtime-generation"],
        "3"
    );
    assert_eq!(patch["spec"]["operatingMode"], "Running");
    assert_eq!(
        patch["spec"]["podTemplate"]["spec"]["volumes"][0]["persistentVolumeClaim"]["claimName"],
        "cma-home-test"
    );
    assert!(calls
        .iter()
        .all(|(line, _)| !line.starts_with("POST ") && !line.starts_with("DELETE ")));
}

#[tokio::test]
async fn suspended_observation_requires_valid_pod_read_and_mutations_require_a_version() {
    let (request, mut object, pvc) = retained(2, None);
    let handle = runtime(&object);
    object["spec"]["operatingMode"] = json!("Suspended");
    let failed = json!({"apiVersion":"v1","kind":"Status","status":"Failure",
        "reason":"InternalError","code":500,"message":"synthetic pod read failure"});
    let fixture = Fixture::start_routed(
        vec![(200, pvc.clone())],
        vec![(200, object.clone())],
        vec![(500, failed)],
    );
    assert!(matches!(
        fixture.client.verify_suspended(&handle, &request).await,
        Err(AdapterError::Unavailable(_))
    ));
    assert_eq!(fixture.calls.lock().unwrap().len(), 3);
    object["spec"]["operatingMode"] = json!("Running");
    object["metadata"]
        .as_object_mut()
        .unwrap()
        .remove("resourceVersion");
    let fixture = Fixture::start(vec![(200, pvc), (200, object)]).await;
    assert!(matches!(
        fixture.client.suspend(&handle, &request).await,
        Err(AdapterError::Rejected(_))
    ));
    assert_eq!(fixture.calls.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn changed_uid_or_image_cannot_be_resumed_or_suspended_by_stale_authority() {
    let (request, mut object, pvc) = retained(2, None);
    let handle = runtime(&object);
    object["metadata"]["uid"] = json!("replacement-crd");
    let fixture = Fixture::start(vec![(200, pvc), (200, object)]).await;
    assert!(matches!(
        fixture.client.suspend(&handle, &request).await,
        Err(AdapterError::Rejected(_))
    ));
    let mut next = request.clone();
    next.metadata
        .insert("cma/runtime-generation".into(), "3".into());
    next.env
        .insert("CHRONO_RUNTIME_GENERATION".into(), "3".into());
    next.image.uri = format!("registry.example/cma@sha256:{}", "b".repeat(64));
    assert!(matches!(
        fixture.client.resume(&handle, &request, &next).await,
        Err(AdapterError::Rejected(_))
    ));
    assert_eq!(fixture.calls.lock().unwrap().len(), 2);
}

fn scoped_retained(
    generation: u64,
    name: Option<&str>,
    reaches: &str,
    model_service: &str,
) -> (crate::provider_model::ProviderSandboxRequest, Value, Value) {
    let (mut request, original, pvc) = retained(generation, name);
    request
        .env
        .insert("CHRONO_SANDBOX_REACHES".into(), reaches.into());
    request.env.insert(
        "CHRONO_PLATFORM_BASE_URL".into(),
        "https://nyx.example".into(),
    );
    request.env.insert(
        "CHRONO_UPSTREAM_BASE_URL".into(),
        format!("https://nyx.example/api/v1/proxy/s/{model_service}"),
    );
    let config = super::super::tests::config();
    let client = AgentSandboxClient::new(
        kube::Client::try_from(kube::Config::new("http://127.0.0.1:1".parse().unwrap())).unwrap(),
        config.clone(),
        "fixture",
    )
    .unwrap();
    let name = original["metadata"]["name"].as_str().unwrap();
    let mut object = serde_json::to_value(
        model::desired_at(&config, &request, &client.control_token(name), name).unwrap(),
    )
    .unwrap();
    for field in ["uid", "resourceVersion", "generation"] {
        object["metadata"][field] = original["metadata"][field].clone();
    }
    (request, object, pvc)
}

#[tokio::test]
async fn scope_resume_keeps_uid_version_and_absent_pod_fences_and_replays_exact_new_identity() {
    let (previous, mut old, pvc) = scoped_retained(2, None, "chrono-llm", "chrono-llm");
    let handle = runtime(&old);
    let name = old["metadata"]["name"].as_str().unwrap().to_owned();
    let (next, mut resumed, _) = scoped_retained(
        3,
        Some(&name),
        "chrono-llm,chrono-llm-public,api-github",
        "chrono-llm-public",
    );
    old["spec"]["operatingMode"] = json!("Suspended");
    resumed["metadata"]["resourceVersion"] = json!("8");
    let fixture = Fixture::start(vec![
        (200, pvc.clone()),
        (200, pvc.clone()),
        (200, old),
        (404, missing()),
        (0, Value::Null),
        (200, pvc.clone()),
        (200, pvc),
        (200, resumed.clone()),
    ])
    .await;
    assert!(matches!(
        fixture.client.resume(&handle, &previous, &next).await,
        Err(AdapterError::Unavailable(_))
    ));
    fixture
        .client
        .resume(&handle, &previous, &next)
        .await
        .unwrap();
    let calls = fixture.calls.lock().unwrap();
    let patches: Vec<_> = calls
        .iter()
        .filter(|(line, _)| line.starts_with("PATCH "))
        .collect();
    assert_eq!(patches.len(), 1);
    let patch = &patches[0].1;
    assert_eq!(patch["metadata"]["uid"], "original-crd");
    assert_eq!(patch["metadata"]["resourceVersion"], "7");
    assert_eq!(patch["spec"], resumed["spec"]);
    assert_eq!(
        patch["metadata"]["annotations"],
        resumed["metadata"]["annotations"]
    );
    assert!(calls[3].0.contains(&format!("/pods/{name}")));
    assert!(calls
        .iter()
        .all(|(line, _)| !line.starts_with("POST ") && !line.starts_with("DELETE ")));
}

#[tokio::test]
async fn scope_resume_refuses_unrelated_runtime_changes_before_kubernetes_io() {
    let (previous, old, _) = scoped_retained(2, None, "chrono-llm", "chrono-llm");
    let handle = runtime(&old);
    let (next, _, _) = scoped_retained(
        3,
        Some(old["metadata"]["name"].as_str().unwrap()),
        "chrono-llm,chrono-llm-public",
        "chrono-llm-public",
    );
    let fixture = Fixture::start(vec![]).await;
    for field in [
        "origin",
        "route",
        "query",
        "platform",
        "tool",
        "image",
        "mount",
        "home",
        "owner",
        "generation",
        "removed-scope",
    ] {
        let mut changed = next.clone();
        match field {
            "origin" => {
                changed.env.insert(
                    "CHRONO_UPSTREAM_BASE_URL".into(),
                    "https://other.example/api/v1/proxy/s/chrono-llm-public".into(),
                );
            }
            "route" => {
                changed.env.insert(
                    "CHRONO_UPSTREAM_BASE_URL".into(),
                    "https://nyx.example/arbitrary".into(),
                );
            }
            "query" => {
                changed.env.insert(
                    "CHRONO_UPSTREAM_BASE_URL".into(),
                    "https://nyx.example/api/v1/proxy/s/chrono-llm-public?changed=1".into(),
                );
            }
            "platform" => {
                changed.env.insert(
                    "CHRONO_PLATFORM_BASE_URL".into(),
                    "https://other.example".into(),
                );
            }
            "tool" => {
                changed.env.insert(
                    "CHRONO_TOOL_PROXY_URL".into(),
                    "https://other.example/mcp".into(),
                );
            }
            "image" => {
                changed.image.uri = format!("registry.example/cma@sha256:{}", "b".repeat(64))
            }
            "mount" => changed.volumes[0].mount_path = "/other".into(),
            "home" => {
                changed
                    .metadata
                    .insert("cma/home-identity".into(), "replacement".into());
            }
            "owner" => {
                changed
                    .metadata
                    .insert("cma/sandbox".into(), "other".into());
            }
            "generation" => {
                changed
                    .env
                    .insert("CHRONO_RUNTIME_GENERATION".into(), "4".into());
            }
            "removed-scope" => {
                changed.env.remove("CHRONO_SANDBOX_REACHES");
            }
            _ => unreachable!(),
        }
        assert!(
            matches!(
                fixture.client.resume(&handle, &previous, &changed).await,
                Err(AdapterError::Rejected(_))
            ),
            "{field}"
        );
    }
    assert!(fixture.calls.lock().unwrap().is_empty());
}

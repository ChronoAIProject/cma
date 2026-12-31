use cma_sandbox_adapter::{
    native_home_snapshot_policy::{
        snapshot_ready_progress, snapshot_requires_source, snapshot_retains_evidence,
    },
    native_home_snapshot_validation::{
        desired_snapshot, desired_spec, dns_subdomain, identity_value, is_already_exists,
        label_value, object_reports_cut, observe_snapshot, validate_content, validate_snapshot,
        SnapshotExpectation,
    },
};
use http::{Request, Response};
use kube::{
    client::Body,
    core::{ApiResource, GroupVersionKind},
    Api, Client,
};
use serde_json::{json, Value};
use std::convert::Infallible;
use tower::service_fn;

#[tokio::test]
async fn snapshot_validation_preserves_typed_refusals() {
    let expected = SnapshotExpectation {
        namespace: "fixture",
        deployment: "fixture-controller",
        name: "snapshot".into(),
        backup_of: "sandbox".into(),
        backup_id: "backup".into(),
        request_json: "{\"intent\":true}".into(),
        spec: desired_spec("retain", "home"),
    };
    let mut object = desired_snapshot(&expected).unwrap();
    assert_eq!(
        validate_snapshot(&object, &expected).err(),
        Some("native home snapshot identity changed")
    );
    object.metadata.uid = Some("snapshot-uid".into());
    assert!(label_value("a_B.c-9"));
    assert!(label_value(&"a".repeat(63)));
    assert!(!label_value(&"a".repeat(64)));
    assert!(!label_value("_bad"));
    assert!(!label_value("bad/label"));
    let label = "a".repeat(63);
    let stem = format!("{label}.{label}.{label}.");
    assert!(dns_subdomain(&format!("{stem}{}", "b".repeat(61))));
    assert!(!dns_subdomain(&format!("{stem}{}", "b".repeat(62))));
    assert!(!dns_subdomain("part..part"));
    assert!(identity_value("provider/id"));
    assert!(!identity_value(" provider/id"));
    assert!(!identity_value("provider\u{0085}id"));
    for (code, reason, accepted) in [
        (409, "AlreadyExists", true),
        (409, "Conflict", false),
        (404, "AlreadyExists", false),
    ] {
        let error: kube::core::Status = serde_json::from_value(json!({
            "status":"Failure","message":"fixture","reason":reason,"code":code
        }))
        .unwrap();
        assert_eq!(
            is_already_exists(&kube::Error::Api(Box::new(error))),
            accepted
        );
    }
    let duration = "2025-01-01T00:00:00Z";
    assert!(!object_reports_cut(&object).unwrap());
    assert!(snapshot_requires_source(None));
    assert!(!snapshot_requires_source(Some(duration)));
    assert!(snapshot_retains_evidence(None, Some(duration)));
    assert!(!snapshot_retains_evidence(Some(duration), None));
    assert!(snapshot_ready_progress(false, true));
    assert!(!snapshot_ready_progress(true, false));

    object.data["status"] = json!({"creationTime": duration, "readyToUse": false});
    assert!(object_reports_cut(&object).unwrap());
    assert!(!validate_snapshot(&object, &expected).unwrap().ready);

    object.data["status"] = json!({"readyToUse":"bad", "error":null, "creationTime": 0});
    assert_eq!(
        validate_snapshot(&object, &expected).err(),
        Some("native home snapshot ready state is malformed")
    );
    object.data["status"]["readyToUse"] = json!(false);
    assert_eq!(
        validate_snapshot(&object, &expected).err(),
        Some("native home snapshot reports provider error")
    );
    object.data["status"]
        .as_object_mut()
        .unwrap()
        .remove("error");
    assert_eq!(
        validate_snapshot(&object, &expected).err(),
        Some("native home snapshot creation time is malformed")
    );

    let content_resource = ApiResource::from_gvk_with_plural(
        &GroupVersionKind::gvk("snapshot.storage.k8s.io", "v1", "VolumeSnapshotContent"),
        "volumesnapshotcontents",
    );
    let service = service_fn(move |request: Request<Body>| {
        assert_eq!(request.method(), http::Method::GET);
        assert_eq!(
            request.uri().path(),
            "/apis/snapshot.storage.k8s.io/v1/volumesnapshotcontents/content"
        );
        async move {
            let object = json!({
                "apiVersion":"snapshot.storage.k8s.io/v1",
                "kind":"VolumeSnapshotContent",
                "metadata":{"uid":"content-uid"},
                "spec":{"volumeSnapshotRef":{
                    "name":"snapshot","namespace":"fixture","uid":"snapshot-uid"
                }}
            });
            Ok::<_, Infallible>(Response::new(Body::from(object.to_string().into_bytes())))
        }
    });
    let contents = Api::all_with(Client::new(service, "fixture"), &content_resource);
    object.data["status"] = json!({"creationTime":duration, "readyToUse":true});
    assert_eq!(
        observe_snapshot(
            &contents,
            &expected,
            &object,
            |_| "read".to_owned(),
            str::to_owned
        )
        .await
        .err()
        .as_deref(),
        Some("native home snapshot is ready without content identity")
    );

    object.data["status"]["boundVolumeSnapshotContentName"] = json!("content");
    assert_eq!(
        observe_snapshot(
            &contents,
            &expected,
            &object,
            |_| "read".to_owned(),
            str::to_owned
        )
        .await
        .err()
        .as_deref(),
        Some("native home snapshot is ready without copy handle")
    );

    let mut content: kube::api::DynamicObject = serde_json::from_value(json!({
        "apiVersion":"snapshot.storage.k8s.io/v1",
        "kind":"VolumeSnapshotContent",
        "metadata":{"uid":"content-uid"},
        "spec":{"volumeSnapshotRef":{"name":"snapshot","namespace":"fixture","uid":"other"}},
        "status":{"snapshotHandle":3}
    }))
    .unwrap();
    assert_eq!(
        validate_content(&content, "fixture", "snapshot-uid", "snapshot"),
        Err("native snapshot content points to another snapshot")
    );
    content.data["spec"]["volumeSnapshotRef"]["uid"] = json!("snapshot-uid");
    assert_eq!(
        validate_content(&content, "fixture", "snapshot-uid", "snapshot"),
        Err("native snapshot copy handle is malformed")
    );
    content.data["status"]["snapshotHandle"] = Value::String("copy-handle".into());
    assert_eq!(
        validate_content(&content, "fixture", "snapshot-uid", "snapshot"),
        Ok(("content-uid".into(), Some("copy-handle".into())))
    );
}

#[test]
fn native_snapshot_observation_requires_exact_ready_evidence() {
    use cma_sandbox_adapter::{
        native_home_snapshot_validation::SnapshotNameInput,
        native_home_snapshots::{
            validate_snapshot_observation, validate_snapshot_request, SnapshotObservationEvidence,
        },
    };

    let request = |epoch| SnapshotNameInput {
        backup_id: "backup",
        backup_of: "sandbox",
        namespace: "fixture",
        pvc_name: "pvc",
        pvc_uid: "pvc-uid",
        snapshot_class: "retain",
        epoch,
    };
    assert!(validate_snapshot_request(request(1)).is_ok());
    assert_eq!(
        validate_snapshot_request(request(0)),
        Err("invalid native home snapshot request")
    );
    let observation = |creation_time, ready| SnapshotObservationEvidence {
        name: "snapshot",
        uid: "snapshot-uid",
        creation_time,
        content_name: Some("content"),
        content_uid: Some("content-uid"),
        handle: Some("handle"),
        ready,
    };
    assert!(validate_snapshot_observation(observation(None, false), "snapshot").is_ok());
    assert!(validate_snapshot_observation(
        observation(Some("2025-01-01T00:00:00Z"), true),
        "snapshot"
    )
    .is_ok());
    assert_eq!(
        validate_snapshot_observation(observation(None, true), "snapshot"),
        Err("ready native snapshot lacks immutable evidence")
    );
    assert_eq!(
        validate_snapshot_observation(observation(Some("bad"), true), "foreign"),
        Err("invalid native home snapshot observation identity")
    );
    assert_eq!(
        validate_snapshot_observation(observation(Some("bad"), true), "snapshot"),
        Err("native home snapshot creation time is malformed")
    );
}

#[tokio::test]
async fn native_snapshot_create_preserves_provider_and_source_order() {
    use cma_sandbox_adapter::{
        native_home_snapshot_policy::snapshot_namespace_matches,
        native_home_snapshots::{create_or_observe_snapshot, verify_snapshot_source},
    };
    use k8s_openapi::api::core::v1::PersistentVolumeClaim;
    use kube::api::DynamicObject;
    use std::sync::{Arc, Mutex};

    assert!(snapshot_namespace_matches("fixture", "fixture"));
    assert!(!snapshot_namespace_matches("other", "fixture"));
    for (post, reason, switch_source, calls) in [
        (
            201u16,
            "",
            0,
            vec![
                "get", "source", "desired", "create", "get", "source", "observe", "source",
            ],
        ),
        (
            409,
            "AlreadyExists",
            0,
            vec![
                "get", "source", "desired", "create", "get", "source", "observe", "source",
            ],
        ),
        (
            409,
            "Conflict",
            0,
            vec!["get", "source", "desired", "create"],
        ),
        (201, "", 1, vec!["get", "source"]),
        (
            201,
            "",
            2,
            vec!["get", "source", "desired", "create", "get", "source"],
        ),
        (
            201,
            "",
            3,
            vec![
                "get", "source", "desired", "create", "get", "source", "observe", "source",
            ],
        ),
    ] {
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let observed = Arc::clone(&recorded);
        let service = service_fn(move |request: Request<Body>| {
            let mut events = observed.lock().unwrap();
            let (code, value) = match (request.method(), request.uri().path()) {
                (method, path)
                    if method == http::Method::POST && path.ends_with("/volumesnapshots") =>
                {
                    events.push("create");
                    if post == 201 {
                        (
                            post,
                            json!({"apiVersion":"snapshot.storage.k8s.io/v1","kind":"VolumeSnapshot"}),
                        )
                    } else {
                        (
                            post,
                            json!({"apiVersion":"v1","kind":"Status","status":"Failure","code":post,"reason":reason}),
                        )
                    }
                }
                (method, path)
                    if method == http::Method::GET
                        && path.ends_with("/volumesnapshots/snapshot") =>
                {
                    let first = events.is_empty();
                    events.push("get");
                    if first {
                        (
                            404,
                            json!({"apiVersion":"v1","kind":"Status","status":"Failure","code":404,"reason":"NotFound"}),
                        )
                    } else {
                        (
                            200,
                            json!({"apiVersion":"snapshot.storage.k8s.io/v1","kind":"VolumeSnapshot","metadata":{"uid":"snapshot-uid"}}),
                        )
                    }
                }
                (method, path)
                    if method == http::Method::GET
                        && path.ends_with("/persistentvolumeclaims/pvc") =>
                {
                    let count = events.iter().filter(|event| **event == "source").count() + 1;
                    events.push("source");
                    let uid = if count == switch_source {
                        "other"
                    } else {
                        "pvc-uid"
                    };
                    (
                        200,
                        json!({"apiVersion":"v1","kind":"PersistentVolumeClaim","metadata":{"namespace":"fixture","uid":uid}}),
                    )
                }
                _ => panic!(
                    "unexpected provider request {} {}",
                    request.method(),
                    request.uri().path()
                ),
            };
            async move {
                Ok::<_, Infallible>(
                    Response::builder()
                        .status(code)
                        .body(Body::from(value.to_string().into_bytes()))
                        .unwrap(),
                )
            }
        });
        let client = Client::new(service, "fixture");
        let resource = ApiResource::from_gvk_with_plural(
            &GroupVersionKind::gvk("snapshot.storage.k8s.io", "v1", "VolumeSnapshot"),
            "volumesnapshots",
        );
        let snapshots = Api::namespaced_with(client.clone(), "fixture", &resource);
        let volumes = Api::<PersistentVolumeClaim>::namespaced(client, "fixture");
        let desired = || {
            recorded.lock().unwrap().push("desired");
            Ok(serde_json::from_value(json!({
                "apiVersion":"snapshot.storage.k8s.io/v1","kind":"VolumeSnapshot","metadata":{"name":"snapshot"}
            })).unwrap())
        };
        let verify = || async {
            verify_snapshot_source(
                &volumes,
                "pvc",
                "fixture",
                "pvc-uid",
                |_| "provider",
                |reason| {
                    assert_eq!(reason, "native home snapshot source identity changed");
                    "source"
                },
            )
            .await
        };
        let events = &recorded;
        let observe = |snapshot: DynamicObject| async move {
            events.lock().unwrap().push("observe");
            assert_eq!(snapshot.metadata.uid.as_deref(), Some("snapshot-uid"));
            Ok(7)
        };
        let result = create_or_observe_snapshot(
            &snapshots,
            "snapshot",
            desired,
            verify,
            observe,
            |_| "provider",
            |_| "snapshot",
        )
        .await;
        let expected = if switch_source > 0 {
            Err("source")
        } else if reason == "Conflict" {
            Err("provider")
        } else {
            Ok(7)
        };
        assert_eq!(result, expected);
        assert_eq!(*recorded.lock().unwrap(), calls);
    }
}

#[test]
fn snapshot_transition_requires_exact_name_and_uid() {
    use cma_sandbox_adapter::native_home_snapshot_policy::snapshot_transition_identity;
    assert!(snapshot_transition_identity("name", "name", "uid", "uid"));
    assert!(!snapshot_transition_identity("name", "other", "uid", "uid"));
    assert!(!snapshot_transition_identity(
        "name", "name", "uid", "other"
    ));
}

#[test]
fn snapshot_content_refusal_starts_with_deletion_and_uid() {
    let mut object: kube::api::DynamicObject = serde_json::from_value(json!({
        "apiVersion":"snapshot.storage.k8s.io/v1",
        "kind":"VolumeSnapshotContent",
        "metadata":{"deletionTimestamp":"2025-01-01T00:00:00Z"}
    }))
    .unwrap();
    let validate = |content: &kube::api::DynamicObject| {
        validate_content(content, "fixture", "snapshot-uid", "snapshot")
    };
    assert_eq!(
        validate(&object),
        Err("native snapshot content is deleting")
    );
    object.metadata.deletion_timestamp = None;
    assert_eq!(
        validate(&object),
        Err("native snapshot content lacks identity")
    );
    object.metadata.uid = Some(String::new());
    assert_eq!(
        validate(&object),
        Err("native snapshot content lacks identity")
    );
    object.metadata.uid = Some("uid".into());
    assert_eq!(
        validate(&object),
        Err("native snapshot content reference is malformed")
    );
}

#[test]
fn pending_snapshot_requires_paired_evidence() {
    use cma_sandbox_adapter::native_home_snapshots::{
        validate_snapshot_observation, SnapshotObservationEvidence,
    };
    for (name, creation_time, content_name, content_uid, handle, expected) in [
        ("snapshot", None, None, None, None, Ok(())),
        (
            "foreign",
            Some("bad"),
            Some("content"),
            None,
            None,
            Err("invalid native home snapshot observation identity"),
        ),
        (
            "snapshot",
            Some("bad"),
            Some("content"),
            None,
            None,
            Err("native home snapshot creation time is malformed"),
        ),
        (
            "snapshot",
            None,
            Some("content"),
            None,
            Some("handle"),
            Err("incomplete native snapshot content identity"),
        ),
        (
            "snapshot",
            None,
            None,
            Some("content-uid"),
            None,
            Err("incomplete native snapshot content identity"),
        ),
        (
            "snapshot",
            None,
            None,
            None,
            Some("handle"),
            Err("incomplete native snapshot copy evidence"),
        ),
        (
            "snapshot",
            None,
            Some("content"),
            Some("content-uid"),
            Some(" bad"),
            Err("incomplete native snapshot copy evidence"),
        ),
        (
            "snapshot",
            None,
            Some("content"),
            Some("content-uid"),
            Some("handle"),
            Ok(()),
        ),
    ] {
        assert_eq!(
            validate_snapshot_observation(
                SnapshotObservationEvidence {
                    name,
                    uid: "snapshot-uid",
                    creation_time,
                    content_name,
                    content_uid,
                    handle,
                    ready: false,
                },
                "snapshot"
            ),
            expected
        );
    }
}

#[tokio::test]
async fn native_snapshot_existing_source_guard_uses_creation_time() {
    use cma_sandbox_adapter::native_home_snapshots::create_or_observe_snapshot;
    use kube::api::DynamicObject;
    use std::sync::Mutex;

    for (status, expected, events) in [
        (None, Ok(()), vec!["source", "observe", "source"]),
        (
            Some(json!({"creationTime":"2025-01-01T00:00:00Z"})),
            Ok(()),
            vec!["observe"],
        ),
        (
            Some(json!({"creationTime":"bad"})),
            Err("native home snapshot creation time is malformed".to_owned()),
            vec![],
        ),
        (
            Some(json!(1)),
            Err("native home snapshot status is malformed".to_owned()),
            vec![],
        ),
    ] {
        let mut object = json!({
            "apiVersion":"snapshot.storage.k8s.io/v1", "kind":"VolumeSnapshot",
            "metadata":{"uid":"snapshot-uid"}
        });
        if let Some(status) = status {
            object["status"] = status;
        }
        let service = service_fn(move |request: Request<Body>| {
            assert_eq!(request.method(), http::Method::GET);
            assert!(request.uri().path().ends_with("/volumesnapshots/snapshot"));
            let body = Body::from(object.to_string().into_bytes());
            async move { Ok::<_, Infallible>(Response::new(body)) }
        });
        let resource = ApiResource::from_gvk_with_plural(
            &GroupVersionKind::gvk("snapshot.storage.k8s.io", "v1", "VolumeSnapshot"),
            "volumesnapshots",
        );
        let snapshots = Api::namespaced_with(Client::new(service, "fixture"), "fixture", &resource);
        let trace = Mutex::new(Vec::new());
        let recorded = &trace;
        let result = create_or_observe_snapshot(
            &snapshots,
            "snapshot",
            || panic!("existing object must never be created"),
            || async {
                trace.lock().unwrap().push("source");
                Ok(())
            },
            |snapshot: DynamicObject| async move {
                assert_eq!(snapshot.metadata.uid.as_deref(), Some("snapshot-uid"));
                recorded.lock().unwrap().push("observe");
                Ok(())
            },
            |_| "provider error".to_owned(),
            str::to_owned,
        )
        .await;
        assert_eq!(result, expected);
        assert_eq!(trace.into_inner().unwrap(), events);
    }
}

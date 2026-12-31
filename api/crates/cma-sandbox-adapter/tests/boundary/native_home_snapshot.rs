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

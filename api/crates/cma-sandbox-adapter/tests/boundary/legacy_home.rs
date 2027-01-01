use std::sync::{Arc, Mutex};

use cma_sandbox_adapter::{legacy_home::*, legacy_home_policy::*};
use http::{Method, Request, Response};
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::{api::DynamicObject, client::Body, Api, Client};
use serde_json::{json, Value};
use tower::service_fn;

#[test]
fn legacy_member_requires_one_exact_live_controller() {
    let owner = json!({
        "apiVersion": "fixture/v1", "kind": "SandboxClaim", "name": "claim",
        "uid": "claim-uid", "controller": true
    });
    let qualifier = |owners: Vec<Value>, version: &str| {
        let observed = serde_json::from_value(json!({
            "apiVersion": "fixture/v1", "kind": "Sandbox",
            "metadata": {"name": "member", "namespace": "fixture", "uid": "member-uid",
                "resourceVersion": version, "ownerReferences": owners}
        }))
        .unwrap();
        legacy_member_owned(
            &observed,
            ("member", "fixture"),
            ("fixture/v1", "claim", "claim-uid"),
        )
    };
    let mut foreign = owner.clone();
    foreign["uid"] = json!("other");
    assert!(qualifier(vec![owner.clone()], "1"));
    assert!(!qualifier(vec![foreign.clone()], "1"));
    assert!(!qualifier(vec![owner.clone(), foreign], "1"));
    assert!(!qualifier(vec![owner], ""));
    assert!(!qualifier(vec![], "1"));
}

#[test]
fn legacy_volume_requires_unpublished_original_authority() {
    let expected = ("seed", "pool");
    assert!(legacy_home_pvc_lineage_matches((Some("seed"), Some("pool")), expected));
    assert!(!legacy_home_pvc_lineage_matches((Some("other"), Some("pool")), expected));
    assert!(!legacy_home_pvc_lineage_matches((Some("seed"), Some("other")), expected));
    assert!(!legacy_home_pvc_lineage_matches((None, Some("pool")), expected));
    assert!(legacy_home_owned_pvc_allowed(true, false, false));
    assert!(!legacy_home_owned_pvc_allowed(false, false, false));
    assert!(!legacy_home_owned_pvc_allowed(true, true, false));
    assert!(!legacy_home_owned_pvc_allowed(true, false, true));
}

#[test]
fn legacy_member_template_preserves_the_canonical_probe() {
    let desired = json!({"podTemplate": {"spec": {
        "initContainers": [{"name": "initialize-home", "image": "init"}],
        "containers": [{"name": "runtime", "image": "runtime", "readinessProbe": {
            "tcpSocket": {"port": 8080}
        }}]
    }}});
    let mut resumed = desired.clone();
    cma_sandbox_adapter::native_runtime_rendering::strip_resumed_native_vct_spec(&mut resumed);
    assert!(matches_member_spec(&desired, &desired, false));
    assert!(!matches_member_spec(&resumed, &desired, false));
    assert!(matches_member_spec(&resumed, &desired, true));
    resumed["podTemplate"]["spec"]["containers"][0]["readinessProbe"] =
        json!({"tcpSocket": {"port": 8081}});
    assert!(!matches_member_spec(&resumed, &desired, true));
    assert_eq!(legacy_home_template_edits((true, true), (true, true)), (true, false));
    assert_eq!(legacy_home_template_edits((false, true), (false, true)), (false, true));
    assert_eq!(legacy_home_template_edits((true, false), (false, false)), (false, false));
}

#[tokio::test]
async fn legacy_home_writes_keep_the_observed_uid_and_version() {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let received = writes.clone();
    let member_row = json!({"apiVersion": "fixture/v1", "kind": "Sandbox",
        "metadata": {"name": "member", "namespace": "fixture", "uid": "member-uid", "resourceVersion": "2"}});
    let volume_row = json!({"apiVersion": "v1", "kind": "PersistentVolumeClaim",
        "metadata": {"name": "home-member", "namespace": "fixture", "uid": "pvc-uid", "resourceVersion": "7"}});
    let member: DynamicObject = serde_json::from_value(member_row.clone()).unwrap();
    let volume: PersistentVolumeClaim = serde_json::from_value(volume_row.clone()).unwrap();
    let client = Client::new(
        service_fn(move |request: Request<Body>| {
            let received = received.clone();
            let row = if request.uri().path().ends_with("/sandboxes/member") {
                member_row.clone()
            } else {
                assert!(request.uri().path().ends_with("/persistentvolumeclaims/home-member"));
                volume_row.clone()
            };
            assert_eq!(request.method(), Method::PATCH);
            async move {
                let bytes = request.into_body().collect_bytes().await.unwrap();
                received.lock().unwrap().push(serde_json::from_slice::<Value>(&bytes).unwrap());
                Ok::<_, std::convert::Infallible>(Response::new(Body::from(
                    serde_json::to_vec(&row).unwrap(),
                )))
            }
        }),
        "fixture",
    );
    let members = super::native_home_store::dynamic(client.clone(), "fixture", "v1", "Sandbox", "sandboxes");
    let volumes = Api::namespaced(client, "fixture");
    let mount = json!([{"name": "home", "persistentVolumeClaim": {"claimName": "home-member"}}]);
    convert_legacy_member(&members, "member", &member, "origin", mount.clone()).await.unwrap();
    let digest = "a".repeat(64);
    retain_legacy_volume(&volumes, "home-member", &volume, "owner", "allocation", &digest, "origin")
        .await
        .unwrap();
    assert_eq!(
        *writes.lock().unwrap(),
        vec![
            json!({"metadata": {"uid": "member-uid", "resourceVersion": "2",
                "annotations": {"cma/native-home-origin": "origin"}},
                "spec": {"volumeClaimTemplates": [], "podTemplate": {"spec": {"volumes": mount}}}}),
            json!({"metadata": {"uid": "pvc-uid", "resourceVersion": "7", "ownerReferences": [],
                "labels": {"cma/home-managed-by": "owner", "cma/home-request": &digest[..52]},
                "annotations": {"cma/home-allocation": "allocation", "cma/home-request-sha256": digest,
                    "cma/native-home-origin": "origin"}}}),
        ]
    );
}

#[test]
fn legacy_home_publication_retained_boundaries() {
    assert!(legacy_home_publication_retained(true, Some(true)));
    assert!(!legacy_home_publication_retained(false, Some(true)));
    assert!(!legacy_home_publication_retained(true, Some(false)));
    assert!(!legacy_home_publication_retained(true, None));
}

#[test]
fn legacy_home_reuse_volume_boundaries() {
    assert!(legacy_home_reuse_volume(true, 0));
    assert!(!legacy_home_reuse_volume(false, 0));
    assert!(!legacy_home_reuse_volume(true, 1));
    assert!(!legacy_home_reuse_volume(true, 2));
}

#[test]
fn legacy_home_member_ready_boundaries() {
    assert!(legacy_home_member_ready(true, Some(true)));
    assert!(!legacy_home_member_ready(false, Some(true)));
    assert!(!legacy_home_member_ready(true, Some(false)));
    assert!(!legacy_home_member_ready(true, None));
}

#[test]
fn legacy_home_drift_allowed_boundaries() {
    assert!(legacy_home_drift_allowed(true, Some(true), Some(true)));
    assert!(!legacy_home_drift_allowed(false, Some(true), Some(true)));
    assert!(!legacy_home_drift_allowed(true, Some(false), Some(true)));
    assert!(!legacy_home_drift_allowed(true, Some(true), Some(false)));
}

#[test]
fn legacy_home_conversion_matches_boundaries() {
    assert!(legacy_home_conversion_matches(true, Some(true), Some(true)));
    assert!(!legacy_home_conversion_matches(false, Some(true), Some(true)));
    assert!(!legacy_home_conversion_matches(true, Some(false), Some(true)));
    assert!(!legacy_home_conversion_matches(true, Some(true), Some(false)));
}

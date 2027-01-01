use cma_sandbox_adapter::native_pvc_policy::*;

#[test]
fn original_volume_authority_and_storage_are_required() {
    assert!(native_pvc_namespace_matches(true, Some("apps"), "apps"));
    assert!(!native_pvc_namespace_matches(false, Some("apps"), "apps"));
    assert!(!native_pvc_namespace_matches(true, Some("other"), "apps"));
    let identity = ("pvc", Some("uid"), Some("1"));
    assert!(native_pvc_identity_matches(identity, ("pvc", "uid"), false));
    assert!(!native_pvc_identity_matches(identity, ("pvc", "uid"), true));
    assert!(!native_pvc_identity_matches(
        ("pvc", Some("uid"), Some("")),
        ("pvc", "uid"),
        false
    ));
    let shape = (true, true, None, true);
    assert!(native_pvc_storage_matches(
        shape,
        (false, false, false, false)
    ));
    for index in 0..4 {
        let mut forbidden = [false; 4];
        forbidden[index] = true;
        let [source, reference, selector, attributes] = forbidden;
        assert!(!native_pvc_storage_matches(
            shape,
            (source, reference, selector, attributes)
        ));
    }
    let owner = Some((
        "agents.x-k8s.io/v1beta1",
        "Sandbox",
        "member",
        "uid",
        Some(true),
    ));
    assert!(native_pvc_owner_matches((1, owner), Some("member"), "uid"));
    assert!(!native_pvc_owner_matches((2, owner), Some("member"), "uid"));
    assert!(!native_pvc_owner_matches((1, owner), Some("other"), "uid"));
    assert!(native_pvc_storage_identity_matches(true, true));
    assert!(!native_pvc_storage_identity_matches(true, false));
    assert!(!native_pvc_storage_identity_matches(false, true));
    assert!(native_pvc_binding_matches((true, true), true));
    assert!(!native_pvc_binding_matches((false, true), true));
    assert!(!native_pvc_binding_matches((true, false), true));
    assert!(!native_pvc_binding_matches((true, true), false));
}

#[tokio::test]
async fn volume_origin_prefers_annotation_and_qualifies_the_first_controller() {
    use cma_sandbox_adapter::{lifecycle::LifecycleError, native_pvc::volume_origin};
    use k8s_openapi::api::core::v1::PersistentVolumeClaim;
    use kube::{
        api::DynamicObject,
        core::{ApiResource, GroupVersionKind},
        Api, Client,
    };
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    let calls = Arc::new(Mutex::new(Vec::new()));
    let recorded_calls = calls.clone();
    let client = Client::new(
        tower::service_fn(move |request: http::Request<kube::client::Body>| {
            let path = request.uri().path().to_owned();
            let member = path.rsplit('/').next().unwrap();
            recorded_calls.lock().unwrap().push(member.to_owned());
            let (status, row) = match member {
                "first" | "replaced" | "unannotated" => {
                    let mut row = json!({
                        "apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
                        "metadata":{"name":member,"uid":"first-uid"}
                    });
                    if member != "unannotated" {
                        row["metadata"]["annotations"] =
                            json!({"cma/native-home-origin":"member-origin"});
                    }
                    (200, row)
                }
                "absent" => (
                    404,
                    json!({"kind":"Status","apiVersion":"v1",
                    "status":"Failure","reason":"NotFound","message":"absent","code":404}),
                ),
                other => panic!("read the wrong controller {other}"),
            };
            async move {
                Ok::<_, std::convert::Infallible>(
                    http::Response::builder()
                        .status(status)
                        .header("Content-Type", "application/json")
                        .body(kube::client::Body::from(serde_json::to_vec(&row).unwrap()))
                        .unwrap(),
                )
            }
        }),
        "test",
    );
    let resource = ApiResource::from_gvk_with_plural(
        &GroupVersionKind::gvk("agents.x-k8s.io", "v1beta1", "Sandbox"),
        "sandboxes",
    );
    let members: Api<DynamicObject> = Api::namespaced_with(client, "test", &resource);
    let volume_for = |name, uid| -> PersistentVolumeClaim {
        serde_json::from_value(json!({
            "metadata":{"name":"home-first","uid":"volume-uid","ownerReferences":[
                {"apiVersion":"v1","kind":"Pod","name":"ignored","uid":"pod-uid","controller":true},
                {"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox","name":name,"uid":uid,"controller":true},
                {"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox","name":"second","uid":"another","controller":true}
            ]}
        })).unwrap()
    };
    let decode = |value: &str| -> Result<String, LifecycleError> {
        if value.is_empty() {
            return Err(LifecycleError::Rejected("invalid origin"));
        }
        Ok(value.into())
    };
    let mut annotated = volume_for("first", "first-uid");
    annotated.metadata.annotations = Some(std::collections::BTreeMap::from([(
        "cma/native-home-origin".into(),
        "direct-origin".into(),
    )]));
    let direct = volume_origin(&annotated, &members, decode, |_, _| {
        panic!("direct annotation unexpectedly came from a member")
    })
    .await
    .unwrap();
    assert_eq!(direct.as_deref(), Some("direct-origin"));
    *annotated
        .metadata
        .annotations
        .as_mut()
        .unwrap()
        .values_mut()
        .next()
        .unwrap() = String::new();
    assert!(matches!(
        volume_origin(&annotated, &members, decode, |_, _| Ok(())).await,
        Err(LifecycleError::Rejected("invalid origin"))
    ));
    assert!(calls.lock().unwrap().is_empty());

    let first = volume_for("first", "first-uid");
    let discovered = volume_origin(&first, &members, decode, |origin, volume| {
        assert_eq!(origin, "member-origin");
        assert_eq!(volume.metadata.uid.as_deref(), Some("volume-uid"));
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(discovered.as_deref(), Some("member-origin"));
    assert_eq!(calls.lock().unwrap().as_slice(), ["first"]);

    let replaced = volume_for("replaced", "old-uid");
    assert!(matches!(
        volume_origin(
            &replaced,
            &members,
            |_| -> Result<String, LifecycleError> {
                panic!("decoded metadata from a different UID")
            },
            |_, _| Ok(())
        )
        .await,
        Err(LifecycleError::Rejected("native PVC owner was replaced"))
    ));
    for member in ["unannotated", "absent"] {
        let volume = volume_for(member, "first-uid");
        assert_eq!(
            volume_origin(&volume, &members, decode, |_, _| Ok(()))
                .await
                .unwrap(),
            None
        );
    }
    assert_eq!(
        calls.lock().unwrap().as_slice(),
        ["first", "replaced", "unannotated", "absent"]
    );
}

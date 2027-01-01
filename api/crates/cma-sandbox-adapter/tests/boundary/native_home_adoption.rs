use std::sync::{Arc, Mutex};

use cma_sandbox_adapter::{lifecycle::LifecycleError, native_home_adoption::*};
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::{
    api::DynamicObject,
    core::{ApiResource, GroupVersionKind},
    Api, Client,
};
use serde_json::{json, Value};

fn sandbox_api(client: Client) -> Api<DynamicObject> {
    Api::namespaced_with(
        client,
        "test",
        &ApiResource::from_gvk_with_plural(
            &GroupVersionKind::gvk("agents.x-k8s.io", "v1beta1", "Sandbox"),
            "sandboxes",
        ),
    )
}

#[tokio::test]
async fn claim_and_member_checks_precede_the_rest_of_the_graph() {
    let client = Client::new(
        tower::service_fn(|request: http::Request<kube::client::Body>| {
            let (status, body) = if request.uri().path().contains("/persistentvolumeclaims/") {
                assert!(request.uri().path().ends_with("/home-original"));
                (
                    429,
                    json!({"apiVersion":"v1","kind":"Status","status":"Failure",
                    "message":"volume is slow","reason":"TooManyRequests","code":429}),
                )
            } else {
                assert!(request.uri().path().ends_with("/original"));
                (
                    200,
                    json!({"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
                    "metadata":{"name":"original","uid":"member-uid"}}),
                )
            };
            async move {
                Ok::<_, std::convert::Infallible>(
                    http::Response::builder()
                        .status(status)
                        .header("Content-Type", "application/json")
                        .body(kube::client::Body::from(serde_json::to_vec(&body).unwrap()))
                        .unwrap(),
                )
            }
        }),
        "test",
    );
    let members = sandbox_api(client.clone());
    let volumes: Api<PersistentVolumeClaim> = Api::namespaced(client, "test");
    let claim = || async {
        Ok(serde_json::from_value(json!({
            "apiVersion":"extensions.agents.x-k8s.io/v1beta1", "kind":"SandboxClaim",
            "metadata":{"name":"original-claim","uid":"claim-uid"}
        }))
        .unwrap())
    };
    let result = read_published_home(
        claim(),
        &members,
        &volumes,
        ("original", "home-original"),
        |claim| {
            assert_eq!(claim.metadata.uid.as_deref(), Some("claim-uid"));
            Err(LifecycleError::Rejected("claim differs"))
        },
        |_| panic!("member checked before Claim"),
    )
    .await;
    assert!(matches!(
        result,
        Err(LifecycleError::Rejected("claim differs"))
    ));

    let member_refusal = |member: &DynamicObject| {
        assert_eq!(member.metadata.uid.as_deref(), Some("member-uid"));
        Err(LifecycleError::Rejected("member differs"))
    };
    let result = read_published_home(
        claim(),
        &members,
        &volumes,
        ("original", "home-original"),
        |_| Ok(()),
        member_refusal,
    )
    .await;
    assert!(matches!(
        result,
        Err(LifecycleError::Rejected("member differs"))
    ));
    let result = read_adoption_dependents(
        &members,
        &volumes,
        "original",
        "home-original",
        member_refusal,
    )
    .await;
    assert!(matches!(
        result,
        Err(LifecycleError::Rejected("member differs"))
    ));
    let result = read_adoption_dependents(&members, &volumes, "original", "home-original", |_| {
        Ok::<_, LifecycleError>(())
    })
    .await;
    assert!(
        matches!(result, Err(LifecycleError::Provider(kube::Error::Api(error))) if error.code == 429)
    );
}

#[tokio::test]
async fn annotation_patch_uses_the_observed_uid_and_version() {
    let patches = Arc::new(Mutex::new(Vec::<(String, Value)>::new()));
    let recorded = patches.clone();
    let client = Client::new(
        tower::service_fn(move |request: http::Request<kube::client::Body>| {
            let recorded = recorded.clone();
            async move {
                assert_eq!(request.method(), http::Method::PATCH);
                let path = request.uri().path().to_owned();
                let bytes = request.into_body().collect_bytes().await.unwrap();
                let body = serde_json::from_slice(&bytes).unwrap();
                recorded.lock().unwrap().push((path, body));
                Ok::<_, std::convert::Infallible>(
                    http::Response::builder()
                        .header("Content-Type", "application/json")
                        .body(kube::client::Body::from(
                            serde_json::to_vec(&json!({
                                "apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
                                "metadata":{"name":"original","uid":"member-uid","resourceVersion":"10"}
                            })).unwrap(),
                        ))
                        .unwrap(),
                )
            }
        }),
        "test",
    );
    let api = sandbox_api(client);
    let original: DynamicObject = serde_json::from_value(json!({
        "apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
        "metadata":{"name":"original","uid":"member-uid","resourceVersion":"9",
            "annotations":{"cma/native-home-origin":"existing"}}
    }))
    .unwrap();
    assert!(
        publish_home_annotation(&api, "original", &original, "existing")
            .await
            .unwrap()
            .is_none()
    );
    assert!(patches.lock().unwrap().is_empty());

    let observed = publish_home_annotation(&api, "original", &original, "updated")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(observed.metadata.resource_version.as_deref(), Some("10"));
    let patches = patches.lock().unwrap();
    assert_eq!(patches.len(), 1);
    assert!(patches[0].0.ends_with("/sandboxes/original"));
    assert_eq!(
        patches[0].1,
        json!({"metadata":{
            "uid":"member-uid", "resourceVersion":"9",
            "annotations":{"cma/native-home-origin":"updated"}
        }})
    );
}

#[tokio::test]
async fn admission_preserves_home_observation_and_original_error_precedence() {
    let original_home = ("claim-uid", "member-uid", "pvc-uid");
    let binding_hold = |error: &&str| *error == "binding hold";
    for (policy, home, expected) in [
        (Ok(()), Ok(original_home), Ok(original_home)),
        (Ok(()), Err("home refusal"), Err("home refusal")),
        (Err("binding hold"), Err("home refusal"), Err("home refusal")),
        (Err("binding hold"), Ok(original_home), Err("binding hold")),
        (Err("policy refusal"), Err("home refusal"), Err("policy refusal")),
    ] {
        let result = admit_native_home(async { policy }, async { home }, binding_hold).await;
        assert_eq!(result, expected);
    }
}

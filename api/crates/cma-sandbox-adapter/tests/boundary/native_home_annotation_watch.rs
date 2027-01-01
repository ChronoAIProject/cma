use std::{
    collections::VecDeque,
    convert::Infallible,
    sync::{Arc, Mutex},
    time::Duration,
};

use cma_sandbox_adapter::native_home_annotation_watch::{
    wait_volume_created, watch_object_until, CLAIM_WATCH_MESSAGES,
};
use http::{Method, Request, Response};
use kube::{api::DynamicObject, client::Body, Api, Client, ResourceExt};
use serde_json::{json, Value};
use tower::service_fn;

use super::native_home_store::dynamic;

fn claim(uid: &str, version: &str) -> Value {
    json!({"apiVersion":"extensions.agents.x-k8s.io/v1beta1","kind":"SandboxClaim",
           "metadata":{"name":"claim","uid":uid,"resourceVersion":version}})
}

#[tokio::test]
async fn binding_watch_refuses_replacement_and_retains_cursor() {
    for (uid, expected) in [("original", Ok(7)), ("replacement", Err("changed"))] {
        let expired = json!({"type":"ERROR","object":{
            "apiVersion":"v1","kind":"Status","status":"Failure","code":410,"reason":"Gone"
        }});
        let done = json!({"type":"MODIFIED","object":claim("original", "22")});
        let mut script =
            VecDeque::from([(Some("resourceVersion=7"), expired), (None, claim(uid, ""))]);
        if uid == "original" {
            script.push_back((Some("watch=true"), done));
        }
        let calls = Arc::new(Mutex::new(script));
        let observed = calls.clone();
        let service = service_fn(move |request: Request<Body>| {
            assert_eq!(request.method(), Method::GET);
            let (expected, row) = observed.lock().unwrap().pop_front().expect("extra Watch");
            let query = request.uri().query();
            if let Some(expected) = expected {
                assert!(query.unwrap().contains(expected), "{query:?}");
                if expected == "watch=true" {
                    assert!(!query.unwrap().contains("resourceVersion=7"));
                }
                assert!(request.uri().path().ends_with("/sandboxclaims"));
            } else {
                assert!(query.is_none());
                assert!(request.uri().path().ends_with("/sandboxclaims/claim"));
            }
            async move {
                Ok::<_, Infallible>(Response::new(Body::from(format!("{row}\n").into_bytes())))
            }
        });
        let api = dynamic(
            Client::new(service, "fixture"),
            "extensions.agents.x-k8s.io",
            "v1beta1",
            "SandboxClaim",
            "sandboxclaims",
        );
        let initial: DynamicObject = serde_json::from_value(claim("original", "7")).unwrap();
        assert_eq!(
            watch_object_until(
                &api,
                initial,
                Duration::from_secs(2),
                CLAIM_WATCH_MESSAGES,
                |row| Ok((row.metadata.resource_version.as_deref() == Some("22")).then_some(7)),
                |_| "provider",
                |_| "rejected",
                |_| "unavailable",
                |detail| {
                    assert_eq!(detail, CLAIM_WATCH_MESSAGES.changed_uid);
                    "changed"
                },
            )
            .await,
            expected,
        );
        assert!(calls.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn volume_watch_only_skips_the_named_get() {
    for (watch_only, pvc_name, expected) in [
        (false, "home", Ok("home")),
        (true, "home", Ok("home")),
        (true, "other", Err("wrong name")),
    ] {
        let service = service_fn(move |request: Request<Body>| {
            assert_eq!(request.method(), Method::GET);
            let query = request.uri().query();
            let pvc = json!({"apiVersion":"v1","kind":"PersistentVolumeClaim",
                "metadata":{"name":pvc_name,"uid":"pvc-uid","resourceVersion":"8"}});
            let body = if let Some(query) = query {
                assert!(query.contains("watch=true"));
                assert_eq!(query.contains("sendInitialEvents=true"), watch_only);
                format!("{}\n", json!({"type":"ADDED","object":pvc}))
            } else {
                assert!(!watch_only);
                assert!(request
                    .uri()
                    .path()
                    .ends_with("/persistentvolumeclaims/home"));
                pvc.to_string()
            };
            async move { Ok::<_, Infallible>(Response::new(Body::from(body.into_bytes()))) }
        });
        let api = Api::namespaced(Client::new(service, "fixture"), "fixture");
        let result = wait_volume_created(
            &api,
            "home",
            Duration::from_secs(2),
            watch_only,
            |_| "provider",
            |detail| {
                assert_eq!(
                    detail,
                    "native v2 PVC watch returned unexpected metadata.name"
                );
                "wrong name"
            },
            |_| "unavailable",
        )
        .await
        .map(|pvc| pvc.name_any());
        assert_eq!(result, expected.map(str::to_owned));
    }
}

use cma_sandbox_adapter::termination::read_runtime_termination;
use cma_sandbox_contract::runtime::RuntimeTermination;
use http::{Method, Request, Response};
use k8s_openapi::api::core::v1::Pod;
use kube::{client::Body, Api, Client};
use serde_json::{json, Value};
use std::convert::Infallible;
use tower::service_fn;

#[tokio::test]
async fn runtime_termination_requires_owned_pod_and_current_finish() {
    let old_finished_at = "2026-01-01T09:00:00Z";
    let current_finished_at = "2026-01-01T09:01:00Z";
    let expired = json!({"reason":"OOMKilled", "exitCode":137, "finishedAt":old_finished_at});
    let current = json!({"reason":"Error", "exitCode":137, "finishedAt":current_finished_at});
    let unfinished = json!({"reason":"OOMKilled", "exitCode":137});
    for (owner, observed, expected) in [
        (
            "retained",
            current,
            Some(RuntimeTermination {
                out_of_memory: false,
                finished_at: current_finished_at.into(),
            }),
        ),
        ("retained", unfinished, None),
        (
            "retained",
            Value::Null,
            Some(RuntimeTermination {
                out_of_memory: true,
                finished_at: old_finished_at.into(),
            }),
        ),
        ("foreign", expired.clone(), None),
    ] {
        let response = json!({
            "apiVersion":"v1", "kind":"Pod",
            "metadata":{"name":"runtime-pod","namespace":"fixture","labels":{"owner":owner}},
            "status":{"containerStatuses":[{
                "name":"runtime", "image":"example", "imageID":"example",
                "ready":false,"restartCount":1,
                "state":{"terminated":observed},
                "lastState":{"terminated":expired}
            }]}
        });
        let client = Client::new(
            service_fn(move |request: Request<Body>| {
                assert_eq!(request.method(), Method::GET);
                assert_eq!(
                    request.uri().path(),
                    "/api/v1/namespaces/fixture/pods/runtime-pod"
                );
                let body = Body::from(response.to_string().into_bytes());
                async move { Ok::<_, Infallible>(Response::new(body)) }
            }),
            "fixture",
        );
        let pods: Api<Pod> = Api::namespaced(client, "fixture");
        let result = read_runtime_termination(&pods, "runtime-pod", |pod| {
            pod.metadata
                .labels
                .as_ref()
                .and_then(|labels| labels.get("owner"))
                .map(String::as_str)
                == Some("retained")
        })
        .await
        .unwrap();
        assert_eq!(result, expected);
    }
}

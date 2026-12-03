use super::*;
use http::{Method, Request, Response};
use kube::client::Body;
use std::{
    io,
    sync::{Arc, Mutex},
};

#[tokio::test]
async fn keyed_native_create_recovers_lost_reply_at_the_same_name_and_uid() {
    let provision = model::direct_native_provision_request();
    let deployment = crate::hosted::HostedDeployment::default();
    let request = deployment.render_request(&provision).unwrap();
    let name = model::name(&request).unwrap();
    assert_eq!(
        request.metadata[ProviderSandboxRequest::NATIVE_ALLOCATION_KEY],
        "sbx-sbx_fixture"
    );

    let allocation = Arc::new(Mutex::new(None::<serde_json::Value>));
    let calls = Arc::new(Mutex::new(Vec::new()));
    let observed_allocation = Arc::clone(&allocation);
    let observed_calls = Arc::clone(&calls);
    let service = tower::service_fn(move |request: Request<Body>| {
        let allocation = Arc::clone(&observed_allocation);
        let calls = Arc::clone(&observed_calls);
        let name = name.clone();
        async move {
            let (head, body) = request.into_parts();
            let collection = "/apis/agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxes";
            calls.lock().unwrap().push(head.method.clone());
            if head.method == Method::POST {
                assert_eq!(head.uri.path(), collection);
                let mut object: serde_json::Value =
                    serde_json::from_slice(&body.collect_bytes().await.unwrap()).unwrap();
                assert_eq!(object["metadata"]["name"], name);
                object["metadata"]["uid"] = json!("original-uid");
                object["metadata"]["resourceVersion"] = json!("7");
                assert!(allocation.lock().unwrap().replace(object).is_none());
                return Err(io::Error::from(io::ErrorKind::ConnectionReset));
            }
            assert_eq!(head.method, Method::GET);
            assert_eq!(head.uri.path(), format!("{collection}/{name}"));
            let observed = allocation.lock().unwrap();
            let (status, json) = match &*observed {
                Some(object) => (200, object.clone()),
                None => (
                    404,
                    json!({"apiVersion":"v1","kind":"Status","status":"Failure",
                    "reason":"NotFound","code":404,"message":"absent"}),
                ),
            };
            Ok(Response::builder()
                .status(status)
                .header(http::header::CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&json).unwrap()))
                .unwrap())
        }
    });
    let client = AgentSandboxClient::new(
        kube::Client::new(service, "cma-test"),
        super::super::tests::config(),
        "fixture",
    )
    .unwrap();

    let original = client.create(&request).await.unwrap();
    assert_eq!(parse_handle(&original).unwrap().1, "original-uid");
    let retry = deployment.render_request(&provision).unwrap();
    assert_eq!(client.create(&retry).await.unwrap(), original);
    allocation.lock().unwrap().as_mut().unwrap()["metadata"]["uid"] = json!("replacement-uid");
    assert!(client.validate_request(&original, &request).await.is_err());
    assert_eq!(
        *calls.lock().unwrap(),
        [
            Method::GET,
            Method::POST,
            Method::GET,
            Method::GET,
            Method::GET,
        ]
    );
}

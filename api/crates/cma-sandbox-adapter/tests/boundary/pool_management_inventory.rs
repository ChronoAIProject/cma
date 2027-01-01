use std::{
    collections::VecDeque,
    convert::Infallible,
    sync::{Arc, Mutex},
};

use cma_sandbox_adapter::{
    claim_inventory_policy::InventoryPageError,
    management_inventory::{list_pool_inventory, PoolInventoryError},
    management_inventory_policy::{pool_inventory_next_page, pool_inventory_register_identity},
};
use http::{Request, Response};
use kube::{
    api::{ApiResource, DynamicObject, GroupVersionKind},
    client::Body,
    Api, Client, ResourceExt,
};
use serde_json::{json, Value};
use tower::service_fn;

fn page(name: &str, uid: Option<&str>, cursor: Option<&str>) -> Value {
    json!({
        "apiVersion": "agents.x-k8s.io/v1alpha1",
        "kind": "SandboxWarmPoolList",
        "metadata": {"resourceVersion": "7", "continue": cursor},
        "items": [{
            "apiVersion": "agents.x-k8s.io/v1alpha1",
            "kind": "SandboxWarmPool",
            "metadata": {"name": name, "uid": uid}
        }]
    })
}

fn scripted_pools(pages: Vec<Value>, events: Arc<Mutex<Vec<String>>>) -> Api<DynamicObject> {
    let pages = Arc::new(Mutex::new(VecDeque::from(pages)));
    let service = service_fn(move |request: Request<Body>| {
        assert_eq!(request.method(), http::Method::GET);
        let query: std::collections::BTreeMap<_, _> =
            url::form_urlencoded::parse(request.uri().query().unwrap().as_bytes())
                .into_owned()
                .collect();
        assert_eq!(query["labelSelector"], "cma/control-plane=owner");
        assert_eq!(query["limit"], "100");
        events.lock().unwrap().push(format!(
            "list:{}",
            query.get("continue").map(String::as_str).unwrap_or("")
        ));
        let reply = pages
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected pool list");
        async move {
            Ok::<_, Infallible>(Response::new(Body::from(
                serde_json::to_vec(&reply).unwrap(),
            )))
        }
    });
    let resource = ApiResource::from_gvk(&GroupVersionKind::gvk(
        "agents.x-k8s.io",
        "v1alpha1",
        "SandboxWarmPool",
    ));
    Api::namespaced_with(Client::new(service, "native"), "native", &resource)
}

#[tokio::test]
async fn inventory_preserves_optional_uids_and_the_order_of_page_effects() {
    for (first_uid, second_name, second_uid, version, allowed) in [
        (None, "second", None, "7", false),
        (Some("known"), "second", Some("known"), "7", false),
        (None, "first", Some("known"), "7", false),
        (None, "second", Some("known"), "8", false),
        (None, "second", Some("known"), "7", true),
    ] {
        let events = Arc::new(Mutex::new(Vec::new()));
        let mut second = page(second_name, second_uid, Some(""));
        second["metadata"]["resourceVersion"] = json!(version);
        let api = scripted_pools(
            vec![page("first", first_uid, Some("original-token")), second],
            events.clone(),
        );
        let result = list_pool_inventory(&api, "owner", |pool| {
            let name = pool.name_any();
            events.lock().unwrap().push(format!("discover:{name}"));
            std::future::ready(Ok::<_, ()>(Some((name, pool.uid()))))
        })
        .await;
        let mut expected = vec!["list:", "discover:first", "list:original-token"];
        if allowed {
            assert_eq!(
                result.unwrap(),
                [
                    ("first".into(), None),
                    ("second".into(), Some("known".into()))
                ],
            );
            expected.push("discover:second");
        } else {
            let refused = if version == "7" {
                InventoryPageError::RepeatedIdentity
            } else {
                InventoryPageError::VersionChanged
            };
            assert!(matches!(result, Err(PoolInventoryError::Page(error)) if error == refused));
        }
        assert_eq!(*events.lock().unwrap(), expected);
    }

    let long_cursor = "é".repeat(8193);
    for discovery in [Ok(Some(())), Err("discovery dependency")] {
        let events = Arc::new(Mutex::new(Vec::new()));
        let api = scripted_pools(
            vec![page("first", Some("original"), Some(&long_cursor))],
            events.clone(),
        );
        let result = list_pool_inventory(&api, "owner", |pool| {
            events
                .lock()
                .unwrap()
                .push(format!("discover:{}", pool.name_any()));
            std::future::ready(discovery)
        })
        .await;
        if discovery.is_ok() {
            assert!(matches!(
                result,
                Err(PoolInventoryError::Page(
                    InventoryPageError::ContinuationDidNotAdvance
                ))
            ));
        } else {
            assert!(matches!(
                result,
                Err(PoolInventoryError::Discovery("discovery dependency"))
            ));
        }
        assert_eq!(*events.lock().unwrap(), ["list:", "discover:first"]);
    }
}

#[test]
fn inventory_identity_and_cursor_refusals_keep_their_priority() {
    use InventoryPageError::*;

    assert_eq!(
        pool_inventory_register_identity(true, Some(true), 10_000),
        Ok(())
    );
    assert_eq!(
        pool_inventory_register_identity(true, Some(true), 10_001),
        Err(IdentityLimit)
    );
    assert_eq!(
        pool_inventory_register_identity(false, Some(true), 10_001),
        Err(RepeatedIdentity)
    );
    assert_eq!(
        pool_inventory_register_identity(true, Some(false), 10_001),
        Err(RepeatedIdentity)
    );
    assert_eq!(
        pool_inventory_register_identity(true, None, 1),
        Err(RepeatedIdentity)
    );

    assert_eq!(pool_inventory_next_page(16_384, Some(true), 99), Ok(()));
    assert_eq!(
        pool_inventory_next_page(16_384, Some(true), 100),
        Err(PageLimit)
    );
    assert_eq!(
        pool_inventory_next_page(16_385, Some(true), 100),
        Err(ContinuationDidNotAdvance)
    );
    assert_eq!(
        pool_inventory_next_page(16_384, Some(false), 100),
        Err(ContinuationDidNotAdvance)
    );
    assert_eq!(
        pool_inventory_next_page(1, None, 1),
        Err(ContinuationDidNotAdvance)
    );
}

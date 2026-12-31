use cma_sandbox_adapter::{
    home_native_recovery::{recover_native_claim, NativeHomeRecoveryError},
    NATIVE_HOME_ANNOTATION,
};
use http::{Method, Request, Response};
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::{client::Body, Api, Client, ResourceExt};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, VecDeque},
    convert::Infallible,
    sync::{Arc, Mutex},
};
use tower::service_fn;

const PREFIX: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123";
const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

type ExpectedList = (Option<String>, (u16, Value));

fn claim(name: &str, marked: bool, label: Option<&str>) -> Value {
    let mut annotations = BTreeMap::new();
    if marked {
        annotations.insert(NATIVE_HOME_ANNOTATION, "");
    }
    let mut labels = BTreeMap::new();
    if let Some(label) = label {
        labels.insert("cma/home-request", label);
    }
    json!({
        "metadata": {"name": name, "annotations": annotations, "labels": labels},
    })
}

fn page(items: Vec<Value>, cursor: Option<&str>) -> (u16, Value) {
    let metadata = cursor.map_or_else(|| json!({}), |cursor| json!({"continue": cursor}));
    (
        200,
        json!({
            "apiVersion": "v1", "kind": "PersistentVolumeClaimList",
            "metadata": metadata, "items": items,
        }),
    )
}

fn claims_api(
    requests: Vec<ExpectedList>,
) -> (Api<PersistentVolumeClaim>, Arc<Mutex<VecDeque<ExpectedList>>>) {
    let requests = Arc::new(Mutex::new(VecDeque::from(requests)));
    let pending = requests.clone();
    let service = service_fn(move |request: Request<Body>| {
        let (cursor, (status, body)) = pending.lock().unwrap().pop_front().unwrap();
        async move {
            assert_eq!(request.method(), Method::GET);
            assert_eq!(
                request.uri().path(),
                "/api/v1/namespaces/native/persistentvolumeclaims"
            );
            let query = url::form_urlencoded::parse(request.uri().query().unwrap().as_bytes())
                .into_owned()
                .collect::<BTreeMap<_, _>>();
            let mut expected = BTreeMap::from([
                ("limit".into(), "200".into()),
                (
                    "labelSelector".into(),
                    format!("cma/home-managed-by=controller,cma/home-request={PREFIX}"),
                ),
            ]);
            if let Some(cursor) = cursor {
                expected.insert("continue".into(), cursor);
            }
            assert_eq!(query, expected);
            Ok::<_, Infallible>(
                Response::builder()
                    .status(status)
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::to_vec(&body).unwrap()))
                    .unwrap(),
            )
        }
    });
    (
        Api::namespaced(Client::new(service, "native"), "native"),
        requests,
    )
}

#[tokio::test]
async fn native_home_inventory_uses_the_original_request_digest_prefix() {
    let (claims, pending) = claims_api(vec![
        (
            None,
            page(
                vec![claim("kept", true, Some(PREFIX))],
                Some("opaque+token/="),
            ),
        ),
        (Some("opaque+token/=".into()), page(vec![], None)),
    ]);
    let mut validated = Vec::new();
    let found = recover_native_claim(&claims, "controller", DIGEST, |claim| {
        validated.push(claim.name_any());
        Ok::<(), ()>(())
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!(found.name_any(), "kept");
    assert_eq!(validated, ["kept"]);
    assert!(pending.lock().unwrap().is_empty());
}

#[tokio::test]
async fn native_home_inventory_validates_each_claim_before_acceptance() {
    for (marked, label) in [(false, Some(PREFIX)), (true, None), (true, Some("other"))] {
        let (claims, pending) =
            claims_api(vec![(None, page(vec![claim("bad", marked, label)], None))]);
        let result = recover_native_claim(&claims, "controller", DIGEST, |claim| {
            assert_eq!(claim.name_any(), "bad");
            Ok::<(), ()>(())
        })
        .await;
        assert!(matches!(
            result,
            Err(NativeHomeRecoveryError::Rejected(
                "native home recovery has conflicting allocation records"
            ))
        ));
        assert!(pending.lock().unwrap().is_empty());
    }
    for validation_failure in [false, true] {
        let (claims, pending) = claims_api(vec![
            (
                None,
                page(vec![claim("first", true, Some(PREFIX))], Some("next")),
            ),
            (
                Some("next".into()),
                page(vec![claim("second", true, Some(PREFIX))], None),
            ),
        ]);
        let mut validated = Vec::new();
        let result = recover_native_claim(&claims, "controller", DIGEST, |claim| {
            let name = claim.name_any();
            validated.push(name.clone());
            if validation_failure && name == "second" {
                return Err("identity refused");
            }
            Ok(())
        })
        .await;
        if validation_failure {
            assert!(matches!(
                result,
                Err(NativeHomeRecoveryError::Claim("identity refused"))
            ));
        } else {
            assert!(matches!(
                result,
                Err(NativeHomeRecoveryError::Rejected(
                    "native home recovery has conflicting allocation records"
                ))
            ));
        }
        assert_eq!(validated, ["first", "second"]);
        assert!(pending.lock().unwrap().is_empty());
    }
    let (claims, pending) = claims_api(vec![
        (
            None,
            page(vec![claim("first", true, Some(PREFIX))], Some("next")),
        ),
        (
            Some("next".into()),
            (
                503,
                json!({"apiVersion": "v1", "kind": "Status",
            "status": "Failure", "message": "try later", "reason": "ServiceUnavailable", "code": 503}),
            ),
        ),
    ]);
    let result = recover_native_claim(&claims, "controller", DIGEST, |_| Ok::<(), ()>(())).await;
    assert!(
        matches!(result, Err(NativeHomeRecoveryError::List(kube::Error::Api(error)))
        if error.code == 503)
    );
    assert!(pending.lock().unwrap().is_empty());
}

#[tokio::test]
async fn native_home_inventory_stops_at_page_64_with_original_precedence() {
    for last_cursor in [None, Some(""), Some("p1"), Some("p64")] {
        let mut requests = Vec::new();
        for number in 1..64 {
            let prior = (number > 1).then(|| format!("p{}", number - 1));
            requests.push((prior, page(vec![], Some(&format!("p{number}")))));
        }
        requests.push((Some("p63".into()), page(vec![], last_cursor)));
        let (claims, pending) = claims_api(requests);
        let result = recover_native_claim(&claims, "controller", DIGEST, |_| -> Result<(), ()> {
            panic!("empty pages contain no claims")
        })
        .await;
        match last_cursor {
            None | Some("") => assert!(matches!(result, Ok(None))),
            Some("p1") => assert!(matches!(
                result,
                Err(NativeHomeRecoveryError::Rejected(
                    "native home recovery inventory did not advance"
                ))
            )),
            _ => assert!(matches!(
                result,
                Err(NativeHomeRecoveryError::Unavailable(
                    "native home recovery inventory exceeds its bound"
                ))
            )),
        }
        assert!(pending.lock().unwrap().is_empty());
    }
}

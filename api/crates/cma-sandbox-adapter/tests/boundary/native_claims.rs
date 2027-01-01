use std::{
    cell::{Cell, RefCell},
    convert::Infallible,
    future::pending,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

use cma_sandbox_adapter::native_claims::{
    claim_or_create, claim_receipt, delete_claim, observe_claim, verify_claim, wait_claim_absent,
    ClaimBinding, NativeClaimError, RetainedClaim,
};
use http::{Method, Request, Response};
use kube::{api::DynamicObject, client::Body, Api, Client};
use serde_json::{json, Value};
use tower::service_fn;

use super::native_home_store::{dynamic, fixture_status};

const PATH: &str =
    "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/fixture/sandboxclaims/claim";

fn claim() -> Value {
    json!({
        "apiVersion": "extensions.agents.x-k8s.io/v1beta1",
        "kind": "SandboxClaim",
        "metadata": {"namespace": "fixture", "name": "claim", "uid": "claim-uid", "resourceVersion": "7"},
        "spec": {"warmPoolRef": {"name": "pool"}},
        "status": {"sandbox": {"name": "member"}},
    })
}

fn object(value: Value) -> DynamicObject {
    serde_json::from_value(value).unwrap()
}

fn status(code: u16, reason: &str) -> Value {
    json!({"apiVersion":"v1","kind":"Status","status":"Failure","code":code,"reason":reason})
}

fn claims(client: Client) -> Api<DynamicObject> {
    dynamic(
        client,
        "extensions.agents.x-k8s.io",
        "v1beta1",
        "SandboxClaim",
        "sandboxclaims",
    )
}

fn retained() -> RetainedClaim<'static> {
    RetainedClaim {
        name: "claim",
        uid: "claim-uid",
        assignment: Some("member"),
    }
}

fn rejection(error: NativeClaimError) -> &'static str {
    match error {
        NativeClaimError::Rejected(detail) => detail,
        other => panic!("expected a Claim rejection, got {other:?}"),
    }
}

#[test]
fn claim_overrides_use_exact_raw_container_shapes() {
    let desired = object(claim());
    for (key, empty, other_empty, filled) in [
        ("env", json!([]), json!({}), json!(["override"])),
        (
            "volumeClaimTemplates",
            json!([]),
            json!({}),
            json!(["override"]),
        ),
        ("lifecycle", json!({}), json!([]), json!({"override": true})),
        (
            "additionalPodMetadata",
            json!({}),
            json!([]),
            json!({"override": true}),
        ),
    ] {
        verify_claim(&object(claim()), &desired).unwrap();
        for allowed in [Value::Null, empty] {
            let mut observed = claim();
            observed["spec"][key] = allowed;
            verify_claim(&object(observed), &desired).unwrap();
        }
        for refused in [other_empty, filled, json!(false), json!(0), json!("")] {
            let mut observed = claim();
            observed["spec"][key] = refused;
            assert_eq!(
                rejection(verify_claim(&object(observed), &desired).unwrap_err()),
                "native claim contains unadmitted overrides",
                "{key}",
            );
        }
    }
}

#[test]
fn claim_journal_requires_key_before_scope() {
    use cma_sandbox_adapter::native_claims_policy::{native_claim_journal, NativeClaimJournal};

    assert!(matches!(
        native_claim_journal(None::<u8>, None, None::<u8>),
        NativeClaimJournal::Ordinary
    ));
    assert!(matches!(
        native_claim_journal(Some(7u8), None, None::<u8>),
        NativeClaimJournal::MissingKey
    ));
    assert!(matches!(
        native_claim_journal(Some(7u8), None, Some(9u8)),
        NativeClaimJournal::MissingKey
    ));
    assert!(matches!(
        native_claim_journal(Some(7u8), Some("key"), None::<u8>),
        NativeClaimJournal::MissingScope
    ));
    assert!(matches!(
        native_claim_journal(Some(7u8), Some("key"), Some(9u8)),
        NativeClaimJournal::Journaled(7, 9)
    ));
}

#[test]
fn claim_receipt_preserves_assignment_and_error_order() {
    let observed = claim_receipt(&object(claim())).unwrap();
    assert_eq!(
        (&*observed.name, &*observed.uid, &*observed.resource_version),
        ("claim", "claim-uid", "7")
    );
    assert_eq!(observed.assignment.as_deref(), Some("member"));
    for name in [Value::Null, json!(""), json!(true), json!(12)] {
        let mut original = claim();
        original["status"]["sandbox"]["name"] = name;
        assert!(claim_receipt(&object(original))
            .unwrap()
            .assignment
            .is_none());
    }
    let mut original = claim();
    original.as_object_mut().unwrap().remove("status");
    assert!(claim_receipt(&object(original))
        .unwrap()
        .assignment
        .is_none());

    let mut invalid = claim();
    invalid["status"]["sandbox"]["name"] = json!("invalid/member");
    invalid["metadata"]["uid"] = Value::Null;
    invalid["metadata"]["resourceVersion"] = Value::Null;
    assert_eq!(
        rejection(claim_receipt(&object(invalid.clone())).unwrap_err()),
        "native claim reports an invalid Sandbox name",
    );
    invalid["status"]["sandbox"]["name"] = Value::Null;
    assert_eq!(
        rejection(claim_receipt(&object(invalid.clone())).unwrap_err()),
        "native claim UID missing",
    );
    invalid["metadata"]["uid"] = json!("claim-uid");
    assert_eq!(
        rejection(claim_receipt(&object(invalid)).unwrap_err()),
        "native claim version missing",
    );
}

#[tokio::test]
async fn existing_claim_does_not_wait_for_a_binding() {
    for speculate in [false, true] {
        let (client, done) = fixture_status(vec![(Method::GET, PATH, 200, claim())]);
        let order = RefCell::new(Vec::new());
        let claims = claims(client);
        let desired = object(claim());
        let observed = claim_or_create::<_, NativeClaimError, _, _, _>(
            &claims,
            &desired,
            ClaimBinding {
                speculate,
                check: pending(),
                validate_pool: || panic!("a retained Claim does not validate the pool again"),
            },
            || {
                order.borrow_mut().push("prepare");
                Ok(Some(7))
            },
            |post, actual| {
                assert_eq!(post, 7);
                assert_eq!(actual.metadata.uid.as_deref(), Some("claim-uid"));
                order.borrow_mut().push("observe");
                std::future::ready(Ok(()))
            },
            |_| async { panic!("a retained Claim is never posted") },
        );
        // Keep a missing early observation from making the fixture hang.
        let observed = tokio::time::timeout(Duration::from_secs(1), observed)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(observed.uid, "claim-uid");
        assert_eq!(*order.borrow(), ["prepare", "observe"]);
        done();
    }
}

#[tokio::test]
async fn claim_lookup_preserves_journal_and_missing_binding_order() {
    for (post, binding_ok) in [(None, true), (Some(7), true), (Some(7), false)] {
        let (client, done) =
            fixture_status(vec![(Method::GET, PATH, 404, status(404, "NotFound"))]);
        let order = RefCell::new(Vec::new());
        let result = claim_or_create::<_, NativeClaimError, _, _, _>(
            &claims(client),
            &object(claim()),
            ClaimBinding {
                speculate: false,
                check: async {
                    order.borrow_mut().push("binding");
                    if binding_ok {
                        Ok(())
                    } else {
                        Err(NativeClaimError::Unavailable("binding pending"))
                    }
                },
                validate_pool: || {
                    order.borrow_mut().push("pool");
                    Ok(())
                },
            },
            || {
                order.borrow_mut().push("prepare");
                Ok(post)
            },
            |_, _| async { panic!("absent Claim has no observation to retain") },
            |received| {
                assert_eq!(received, post);
                order.borrow_mut().push("create");
                std::future::ready(Ok(object(claim())))
            },
        )
        .await;
        if binding_ok {
            assert_eq!(result.unwrap().uid, "claim-uid");
            assert_eq!(*order.borrow(), ["prepare", "pool", "binding", "create"]);
        } else {
            assert!(matches!(
                result,
                Err(NativeClaimError::Unavailable("binding pending"))
            ));
            assert_eq!(*order.borrow(), ["prepare", "pool", "binding"]);
        }
        done();
    }

    let (client, done) = fixture_status(vec![(Method::GET, PATH, 503, status(503, "Unavailable"))]);
    let result = claim_or_create::<(), NativeClaimError, _, _, _>(
        &claims(client),
        &object(claim()),
        ClaimBinding {
            speculate: false,
            check: pending(),
            validate_pool: || panic!("a lookup error does not validate the pool"),
        },
        || Err(NativeClaimError::Rejected("journal admission failed")),
        |_, _| async { panic!("a lookup error has no observation") },
        |_| async { panic!("a lookup error cannot create") },
    )
    .await;
    assert_eq!(rejection(result.unwrap_err()), "journal admission failed");
    done();
}

#[tokio::test]
async fn observed_claim_keeps_its_original_identity_and_assignment() {
    let desired = object(claim());
    let (client, done) = fixture_status(Vec::new());
    for original in [
        RetainedClaim {
            name: "other",
            ..retained()
        },
        RetainedClaim {
            uid: "invalid/uid",
            ..retained()
        },
    ] {
        assert_eq!(
            rejection(
                observe_claim(&claims(client.clone()), original, &desired)
                    .await
                    .unwrap_err()
            ),
            "native claim receipt is invalid",
        );
    }
    done();

    let (client, done) = fixture_status(vec![(Method::GET, PATH, 200, claim())]);
    let original = RetainedClaim {
        assignment: None,
        ..retained()
    };
    let (observed, actual) = observe_claim(&claims(client), original, &desired)
        .await
        .unwrap();
    assert_eq!(observed.assignment.as_deref(), Some("member"));
    assert_eq!(actual.data["status"]["sandbox"]["name"], "member");
    done();

    for (path, replacement, detail) in [
        ("uid", json!("new-uid"), "native claim UID changed"),
        (
            "assignment",
            json!("other-member"),
            "native claim changed its assigned Sandbox",
        ),
        (
            "assignment",
            Value::Null,
            "native claim changed its assigned Sandbox",
        ),
    ] {
        let mut observed = claim();
        if path == "uid" {
            observed["metadata"]["uid"] = replacement;
        } else {
            observed["status"]["sandbox"]["name"] = replacement;
        }
        let (client, done) = fixture_status(vec![(Method::GET, PATH, 200, observed)]);
        assert_eq!(
            rejection(
                observe_claim(&claims(client), retained(), &desired)
                    .await
                    .unwrap_err()
            ),
            detail,
        );
        done();
    }
}

#[tokio::test(start_paused = true)]
async fn claim_absence_refuses_replacement_and_times_out() {
    let mut replacement = claim();
    replacement["metadata"]["uid"] = json!("new-uid");
    let (client, done) = fixture_status(vec![(Method::GET, PATH, 200, replacement)]);
    assert_eq!(
        rejection(
            wait_claim_absent(&claims(client), "claim", "claim-uid")
                .await
                .unwrap_err()
        ),
        "native claim UID changed during retirement",
    );
    done();

    let (client, done) = fixture_status(vec![
        (Method::GET, PATH, 200, claim()),
        (Method::GET, PATH, 404, status(404, "NotFound")),
    ]);
    let start = tokio::time::Instant::now();
    wait_claim_absent(&claims(client), "claim", "claim-uid")
        .await
        .unwrap();
    assert_eq!(start.elapsed(), Duration::from_millis(500));
    done();

    let service = service_fn(|request: Request<Body>| {
        assert_eq!(request.method(), Method::GET);
        assert_eq!(request.uri().path(), PATH);
        pending::<Result<Response<Body>, Infallible>>()
    });
    let start = tokio::time::Instant::now();
    let result = wait_claim_absent(
        &claims(Client::new(service, "fixture")),
        "claim",
        "claim-uid",
    )
    .await;
    assert!(matches!(
        result,
        Err(NativeClaimError::Unavailable(
            "native claim retirement is still pending"
        ))
    ));
    assert_eq!(start.elapsed(), Duration::from_secs(120));
}

#[tokio::test]
async fn delete_confirms_after_read_and_uses_actual_preconditions() {
    for (code, reason) in [(200, ""), (404, "NotFound"), (409, "Conflict")] {
        let step = Arc::new(AtomicUsize::new(0));
        let provider_step = step.clone();
        let service = service_fn(move |request: Request<Body>| {
            let call = provider_step.fetch_add(1, Ordering::SeqCst);
            async move {
                assert_eq!(request.uri().path(), PATH);
                let (code, body) = match call {
                    0 => {
                        assert_eq!(request.method(), Method::GET);
                        let mut actual = claim();
                        actual["metadata"]["resourceVersion"] = json!("8");
                        (200, actual)
                    }
                    2 => {
                        assert_eq!(request.method(), Method::DELETE);
                        let body = request.into_body().collect_bytes().await.unwrap();
                        let options: Value = serde_json::from_slice(&body).unwrap();
                        assert_eq!(options["propagationPolicy"], "Foreground");
                        assert_eq!(
                            options["preconditions"],
                            json!({"uid":"claim-uid","resourceVersion":"8"})
                        );
                        (
                            code,
                            if code == 200 {
                                claim()
                            } else {
                                status(code, reason)
                            },
                        )
                    }
                    _ => panic!("unexpected provider operation {call}"),
                };
                Ok::<_, Infallible>(
                    Response::builder()
                        .status(code)
                        .body(Body::from(serde_json::to_vec(&body).unwrap()))
                        .unwrap(),
                )
            }
        });
        let result = delete_claim::<NativeClaimError>(
            &claims(Client::new(service, "fixture")),
            retained(),
            &object(claim()),
            async {
                assert_eq!(step.fetch_add(1, Ordering::SeqCst), 1);
                Ok(())
            },
        )
        .await;
        if code == 409 {
            assert!(
                matches!(result, Err(NativeClaimError::Provider(kube::Error::Api(error))) if error.code == code)
            );
        } else {
            result.unwrap();
        }
        assert_eq!(step.load(Ordering::SeqCst), 3);
    }

    let (client, done) = fixture_status(vec![(Method::GET, PATH, 200, claim())]);
    let result =
        delete_claim::<NativeClaimError>(&claims(client), retained(), &object(claim()), async {
            Err(NativeClaimError::Unavailable("guard lost"))
        })
        .await;
    assert!(matches!(
        result,
        Err(NativeClaimError::Unavailable("guard lost"))
    ));
    done();

    let mut deleting = claim();
    deleting["metadata"]["deletionTimestamp"] = json!("2026-01-01T00:00:00Z");
    for (code, response) in [(200, deleting), (404, status(404, "NotFound"))] {
        let (client, done) = fixture_status(vec![(Method::GET, PATH, code, response)]);
        delete_claim::<NativeClaimError>(&claims(client), retained(), &object(claim()), async {
            panic!("a deleting or absent Claim must not take the guard");
        })
        .await
        .unwrap();
        done();
    }
}

#[tokio::test]
async fn delete_refuses_changed_uid_and_assignment_before_the_guard() {
    for (kind, detail) in [
        ("uid", "native claim UID changed before deletion"),
        (
            "assignment",
            "native claim changed its assigned Sandbox before deletion",
        ),
    ] {
        let mut observed = claim();
        if kind == "uid" {
            observed["metadata"]["uid"] = json!("replacement");
            observed["spec"]["env"] = json!(["override"]);
        } else {
            observed["status"]["sandbox"]["name"] = json!("other");
        }
        let (client, done) = fixture_status(vec![(Method::GET, PATH, 200, observed)]);
        let called = Cell::new(false);
        let result = delete_claim::<NativeClaimError>(
            &claims(client),
            retained(),
            &object(claim()),
            async {
                called.set(true);
                Ok(())
            },
        )
        .await;
        assert_eq!(rejection(result.unwrap_err()), detail);
        assert!(!called.get());
        done();
    }
}

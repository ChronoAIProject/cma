use cma_sandbox_adapter::{
    native_home_proof::{
        prove_native_home_version, NativeHomeProofError, NativeHomeRead, NativeHomeRevision,
    },
    native_vct_recovery_policy::MemberSpecError,
};
use http::{Method, Request, Response};
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::{
    api::DynamicObject,
    client::Body,
    core::{ApiResource, GroupVersionKind},
    Api, Client,
};
use serde_json::{json, Value};
use std::{cell::Cell, convert::Infallible};
use tower::service_fn;

type Reply = (u16, Value);

fn observed(kind: &str, name: &str, uid: &str, version: &str) -> Reply {
    let mut resource = json!({
        "apiVersion": "agents.x-k8s.io/v1alpha1",
        "kind": kind,
        "metadata": {"namespace": "fixture", "name": name, "uid": uid, "resourceVersion": version},
    });
    if kind == "SandboxClaim" {
        resource["metadata"]["annotations"] = json!({"cma/native-home-origin": "\"origin\""});
    } else if kind == "PersistentVolumeClaim" {
        resource["apiVersion"] = json!("v1");
    }
    (200, resource)
}

fn missing() -> Reply {
    (
        404,
        json!({"apiVersion":"v1","kind":"Status","status":"Failure","code":404,"reason":"NotFound","message":"missing"}),
    )
}

fn originals() -> [Reply; 3] {
    [
        observed("SandboxClaim", "claim", "claim-uid", "1"),
        observed("Sandbox", "member", "member-uid", "2"),
        observed("PersistentVolumeClaim", "volume", "volume-uid", "3"),
    ]
}

async fn observe(
    responses: [Reply; 3],
    prior: Option<&NativeHomeRevision>,
    validate_claim: impl FnOnce(),
    member_spec: Result<bool, MemberSpecError<&'static str>>,
    attachment: Result<&'static str, &'static str>,
) -> Result<(DynamicObject, Option<NativeHomeRevision>, bool), NativeHomeProofError<&'static str>> {
    observe_with_desired_name(
        responses,
        prior,
        "claim",
        validate_claim,
        member_spec,
        attachment,
    )
    .await
}

async fn observe_with_desired_name(
    responses: [Reply; 3],
    prior: Option<&NativeHomeRevision>,
    desired_name: &str,
    validate_claim: impl FnOnce(),
    member_spec: Result<bool, MemberSpecError<&'static str>>,
    attachment: Result<&'static str, &'static str>,
) -> Result<(DynamicObject, Option<NativeHomeRevision>, bool), NativeHomeProofError<&'static str>> {
    let [claim, member, volume] = responses;
    let service = service_fn(move |request: Request<Body>| {
        assert_eq!(request.method(), Method::GET);
        let (status, value) = match request.uri().path() {
            "/apis/agents.x-k8s.io/v1alpha1/namespaces/fixture/sandboxclaims/claim" => &claim,
            "/apis/agents.x-k8s.io/v1alpha1/namespaces/fixture/sandboxes/member" => &member,
            "/api/v1/namespaces/fixture/persistentvolumeclaims/volume" => &volume,
            path => panic!("unexpected provider operation: {path}"),
        };
        let response = Response::builder()
            .status(*status)
            .header("content-type", "application/json")
            .body(Body::from(serde_json::to_vec(value).unwrap()))
            .unwrap();
        async move { Ok::<_, Infallible>(response) }
    });
    let client = Client::new(service, "fixture");
    let dynamic_api = |kind, plural| {
        Api::namespaced_with(
            client.clone(),
            "fixture",
            &ApiResource::from_gvk_with_plural(
                &GroupVersionKind::gvk("agents.x-k8s.io", "v1alpha1", kind),
                plural,
            ),
        )
    };
    let claims = dynamic_api("SandboxClaim", "sandboxclaims");
    let members = dynamic_api("Sandbox", "sandboxes");
    let volumes: Api<PersistentVolumeClaim> = Api::namespaced(client, "fixture");
    prove_native_home_version(
        NativeHomeRead {
            claims: &claims,
            claim_name: "claim",
            claim_uid: "claim-uid",
            members: &members,
            member_name: "member",
            volumes: &volumes,
            volume_name: "volume",
            origin: &String::from("origin"),
            home: &"home",
        },
        prior,
        || {
            let desired = observed("SandboxClaim", desired_name, "claim-uid", "1").1;
            Ok(serde_json::from_value(desired).unwrap())
        },
        |_, _| {
            validate_claim();
            Ok(())
        },
        |_| Ok(Some("member".to_owned())),
        |_| Ok(member_spec),
        |_| attachment,
    )
    .await
}

#[tokio::test]
async fn native_home_claim_requires_matching_name_and_uid() {
    for (desired, observed_uid) in [
        ("replacement-name", "claim-uid"),
        ("claim", "replacement-uid"),
    ] {
        let mut responses = originals();
        responses[0].1["metadata"]["uid"] = json!(observed_uid);
        let validated = Cell::new(false);
        let result = observe_with_desired_name(
            responses,
            None,
            desired,
            || validated.set(true),
            Ok(true),
            Ok("home"),
        )
        .await;
        assert!(validated.get());
        assert!(matches!(
            result,
            Err(NativeHomeProofError::Rejected("native claim UID changed"))
        ));
    }
}

#[tokio::test]
async fn only_the_exact_three_live_revisions_can_reuse_home_authority() {
    let Ok((_, Some(prior), false)) = observe(originals(), None, || {}, Ok(true), Ok("home")).await
    else {
        panic!("expected a complete, fully qualified first read");
    };
    assert!(matches!(
        observe(
            originals(),
            Some(&prior),
            || panic!("rechecked exact revision"),
            Ok(true),
            Ok("home")
        )
        .await,
        Ok((_, Some(_), true))
    ));
    for index in 0..3 {
        for field in ["uid", "resourceVersion", "deletionTimestamp"] {
            let mut changed = originals();
            changed[index].1["metadata"][field] = if field == "deletionTimestamp" {
                json!("2026-12-31T20:00:00Z")
            } else {
                json!("changed")
            };
            let validated = Cell::new(false);
            let result = observe(
                changed,
                Some(&prior),
                || validated.set(true),
                Ok(true),
                Ok("home"),
            )
            .await;
            assert!(
                validated.get(),
                "resource {index} field {field} must reach full validation"
            );
            if index == 0 && field == "uid" {
                assert!(matches!(
                    result,
                    Err(NativeHomeProofError::Rejected("native claim UID changed"))
                ));
            } else if field == "deletionTimestamp" {
                assert!(matches!(result, Ok((_, None, false))));
            } else {
                assert!(matches!(result, Ok((_, Some(_), false))));
            }
        }
        let mut responses = originals();
        responses[index] = missing();
        let result = observe(responses, Some(&prior), || {}, Ok(true), Ok("home")).await;
        let message = [
            "native claim no longer exists",
            "native Sandbox no longer exists",
            "native PVC no longer exists",
        ][index];
        assert!(
            matches!(result, Err(NativeHomeProofError::Unavailable(actual)) if actual == message)
        );
    }
}

#[tokio::test]
async fn native_home_volume_failure_wins_over_member_spec_drift() {
    let (rows, mut no_volume) = (originals(), originals());
    no_volume[2] = missing();
    assert!(matches!(
        observe(
            no_volume,
            None,
            || {},
            Err(MemberSpecError::Drifted),
            Ok("home")
        )
        .await,
        Err(NativeHomeProofError::Unavailable(
            "native PVC no longer exists"
        ))
    ));
    assert!(matches!(
        observe(
            rows.clone(),
            None,
            || {},
            Err(MemberSpecError::Drifted),
            Err("wrong pvc")
        )
        .await,
        Err(NativeHomeProofError::Authority("wrong pvc"))
    ));
    assert!(matches!(
        observe(
            rows.clone(),
            None,
            || {},
            Err(MemberSpecError::Drifted),
            Ok("other home")
        )
        .await,
        Err(NativeHomeProofError::Rejected(
            "native home identity changed"
        ))
    ));
    assert!(matches!(
        observe(rows, None, || {}, Err(MemberSpecError::Drifted), Ok("home")).await,
        Err(NativeHomeProofError::Drifted)
    ));
}

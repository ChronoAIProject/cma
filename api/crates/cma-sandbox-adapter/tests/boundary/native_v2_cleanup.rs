use std::{
    collections::VecDeque,
    convert::Infallible,
    sync::{Arc, Mutex},
};

use cma_sandbox_adapter::{
    native_v2_cleanup::{
        retirement_ownership, AbortedClaimAbsence, AbortedClaimCheckpoint, AbortedClaimError,
        NativeV2Cleanup, RetirementOwnership,
    },
    v2_cleanup_policy::{
        aborted_first_owner_ref, aborted_member_matches, aborted_pod_matches, aborted_pvc_matches,
        aborted_pvc_needs_delete,
    },
};
use http::{Method, Request, Response};
use kube::{api::DynamicObject, client::Body, Api, Client};
use serde_json::{json, Value};
use tower::service_fn;

use super::native_cleanup_inventory::dynamic;

#[test]
fn cleanup_actions_keep_discovery_before_delete() {
    use cma_sandbox_adapter::v2_cleanup_policy::{
        aborted_cleanup_action, aborted_delete_action, aborted_unlinked_descendants,
        aborted_volume_observation_matches, same_checkpoint_field, AbortedCheckpointFields,
        AbortedCleanupAction, AbortedDeleteAction,
    };

    let before = AbortedCheckpointFields {
        claim: None,
        member_name: None,
        member_uid: None,
        volume: None,
    };
    for after in [
        AbortedCheckpointFields {
            claim: Some("claim"),
            ..before
        },
        AbortedCheckpointFields {
            member_name: Some("member"),
            ..before
        },
        AbortedCheckpointFields {
            member_uid: Some("member"),
            ..before
        },
        AbortedCheckpointFields {
            volume: Some("volume"),
            ..before
        },
    ] {
        for delete_permitted in [false, true] {
            assert!(matches!(
                aborted_cleanup_action(before, after, delete_permitted),
                AbortedCleanupAction::Checkpoint
            ));
        }
    }
    assert!(same_checkpoint_field(None, None));
    assert!(!same_checkpoint_field(Some("uid"), None));
    assert!(matches!(
        aborted_cleanup_action(before, before, false),
        AbortedCleanupAction::Wait
    ));
    assert!(matches!(
        aborted_cleanup_action(before, before, true),
        AbortedCleanupAction::Delete
    ));
    assert!(aborted_unlinked_descendants(
        None,
        None,
        Some(Some("member")),
        None
    ));
    assert!(aborted_unlinked_descendants(
        None,
        None,
        None,
        Some(Some("member"))
    ));
    assert!(!aborted_unlinked_descendants(
        Some("retained-member"),
        None,
        Some(Some("retained-member")),
        None
    ));
    assert!(aborted_volume_observation_matches(
        Some("member"),
        "member",
        None,
        "volume"
    ));
    assert!(aborted_volume_observation_matches(
        None,
        "member",
        Some("volume"),
        "volume"
    ));
    assert!(!aborted_volume_observation_matches(
        Some("other"),
        "member",
        Some("other"),
        "volume"
    ));
    assert!(matches!(
        aborted_delete_action(true, None),
        AbortedDeleteAction::Wait
    ));
    assert!(matches!(
        aborted_delete_action(false, Some(404)),
        AbortedDeleteAction::Absent
    ));
    assert!(matches!(
        aborted_delete_action(false, Some(412)),
        AbortedDeleteAction::Retry
    ));
    assert!(matches!(
        aborted_delete_action(false, Some(403)),
        AbortedDeleteAction::ProviderError
    ));
    assert!(matches!(
        aborted_delete_action(false, None),
        AbortedDeleteAction::ProviderError
    ));
}

#[test]
fn retirement_ownership_preserves_refusal_precedence() {
    let mut observed: DynamicObject = serde_json::from_value(json!({
        "apiVersion":"extensions.agents.x-k8s.io/v1beta1", "kind":"SandboxWarmPool",
        "metadata":{"name":"pool","namespace":"foreign","uid":"observed","labels":{"cma/control-plane":"owner"},
                    "annotations":{"cma/native-pool-config":"different"}}
    })).unwrap();
    let verify = |observed: &DynamicObject| {
        retirement_ownership(
            observed,
            "fixture",
            "owner",
            Some("uid"),
            "SandboxWarmPool",
            "digest",
        )
    };
    assert!(matches!(verify(&observed), RetirementOwnership::Foreign));
    observed.metadata.namespace = Some("fixture".into());
    assert!(matches!(verify(&observed), RetirementOwnership::UidChanged));
    observed.metadata.uid = Some("uid".into());
    assert!(matches!(
        verify(&observed),
        RetirementOwnership::DefinitionChanged
    ));
    observed
        .metadata
        .annotations
        .as_mut()
        .unwrap()
        .insert("cma/native-pool-config".into(), "digest".into());
    assert!(matches!(verify(&observed), RetirementOwnership::Original));
}

#[test]
fn retained_descendant_identity_does_not_follow_replacements() {
    let owners = [
        ("api", "kind", "name", ""),
        ("api", "kind", "name", "original"),
        ("api", "kind", "name", "later"),
    ];
    assert_eq!(
        aborted_first_owner_ref(&owners, "api", "kind", "name"),
        Some(1)
    );
    assert_eq!(
        aborted_first_owner_ref(&owners, "api", "kind", "foreign"),
        None
    );
    assert!(aborted_member_matches(
        Some("member"),
        "member",
        Some("claim"),
        None
    ));
    assert!(aborted_member_matches(
        None,
        "member",
        Some("claim"),
        Some("claim")
    ));
    assert!(!aborted_member_matches(
        Some("member"),
        "other",
        Some("claim"),
        Some("claim")
    ));
    assert!(!aborted_member_matches(None, "member", None, Some("claim")));
    assert!(!aborted_pod_matches(None, "member"));
    assert!(!aborted_pod_matches(Some("member"), "other"));
    assert!(aborted_pod_matches(Some("member"), "member"));
    assert!(aborted_pvc_matches(Some("volume"), "volume", None, None));
    assert!(!aborted_pvc_matches(None, "volume", None, Some("member")));
    assert!(!aborted_pvc_matches(
        Some("volume"),
        "other",
        Some("member"),
        Some("member")
    ));
    assert!(aborted_pvc_needs_delete(0, false));
    assert!(!aborted_pvc_needs_delete(1, false));
    assert!(!aborted_pvc_needs_delete(0, true));
}

#[tokio::test]
async fn foreign_live_member_does_not_supply_descendant_custody() {
    for (recorded, live_member, live_pod, live_pvc, expected) in [
        (
            AbortedClaimCheckpoint::default(),
            true,
            true,
            true,
            Some("member"),
        ),
        (
            AbortedClaimCheckpoint {
                sandbox_name: Some("member".into()),
                ..Default::default()
            },
            true,
            false,
            false,
            Some("member"),
        ),
        (
            AbortedClaimCheckpoint {
                claim_uid: Some("original-claim".into()),
                sandbox_name: Some("member".into()),
                ..Default::default()
            },
            true,
            true,
            true,
            Some("member"),
        ),
        (
            AbortedClaimCheckpoint::default(),
            false,
            true,
            false,
            Some("descendant"),
        ),
        (
            AbortedClaimCheckpoint::default(),
            false,
            false,
            true,
            Some("descendant"),
        ),
        (
            AbortedClaimCheckpoint {
                claim_uid: Some("original-claim".into()),
                sandbox_name: Some("member".into()),
                ..Default::default()
            },
            false,
            false,
            true,
            Some("descendant"),
        ),
        (
            AbortedClaimCheckpoint {
                pvc_uid: Some("foreign-child".into()),
                ..Default::default()
            },
            false,
            false,
            true,
            Some("known volume"),
        ),
        (AbortedClaimCheckpoint::default(), false, false, false, None),
    ] {
        let target = if recorded.sandbox_name.is_some() {
            "member"
        } else {
            "claim"
        };
        let calls = Arc::new(Mutex::new(Vec::new()));
        let observed = calls.clone();
        let service = service_fn(move |request: Request<Body>| {
            assert_eq!(
                request.method(),
                Method::GET,
                "a foreign owner cannot authorize writes"
            );
            let path = request.uri().path().to_owned();
            observed.lock().unwrap().push(path.clone());
            let missing = || {
                (
                    404,
                    json!({"apiVersion":"v1","kind":"Status","status":"Failure","code":404,"reason":"NotFound"}),
                )
            };
            let (status, row) = if path.ends_with("/sandboxclaims/claim") {
                missing()
            } else if path.ends_with(&format!("/sandboxes/{target}")) {
                if live_member {
                    (
                        200,
                        json!({"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
                        "metadata":{"name":target,"uid":"foreign-member","resourceVersion":"42",
                            "ownerReferences":[{"apiVersion":"extensions.agents.x-k8s.io/v1beta1","kind":"SandboxClaim","name":"claim","uid":"foreign-claim"}]}}),
                    )
                } else {
                    missing()
                }
            } else {
                let (kind, name, present) = if path.ends_with(&format!("/pods/{target}")) {
                    ("Pod", target.to_owned(), live_pod)
                } else {
                    assert!(path.ends_with(&format!("/persistentvolumeclaims/home-{target}")));
                    ("PersistentVolumeClaim", format!("home-{target}"), live_pvc)
                };
                if present {
                    (
                        200,
                        json!({"apiVersion":"v1","kind":kind,
                        "metadata":{"name":name,"uid":"foreign-child","resourceVersion":"43",
                            "labels":{"cma/control-plane":"owner"},
                            "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox","name":target,"uid":"foreign-member"}]}}),
                    )
                } else {
                    missing()
                }
            };
            async move {
                Ok::<_, Infallible>(
                    Response::builder()
                        .status(status)
                        .body(Body::from(row.to_string().into_bytes()))
                        .unwrap(),
                )
            }
        });
        let client = Client::new(service, "fixture");
        let claims = dynamic(
            client.clone(),
            "extensions.agents.x-k8s.io",
            "v1beta1",
            "SandboxClaim",
            "sandboxclaims",
        );
        let members = dynamic(
            client.clone(),
            "agents.x-k8s.io",
            "v1beta1",
            "Sandbox",
            "sandboxes",
        );
        let pods = dynamic(client.clone(), "", "v1", "Pod", "pods");
        let volumes = Api::namespaced(client, "fixture");
        let cleanup = NativeV2Cleanup {
            claims: &claims,
            members: &members,
            pods: &pods,
            volumes: &volumes,
            namespace: "fixture",
            deployment: "owner",
        };
        let actual = cleanup
            .delete_aborted_claim_and_confirm_absent("claim", &"a".repeat(64), &recorded)
            .await;
        match expected {
            Some("member") => assert!(matches!(actual, Err(AbortedClaimError::Unavailable(
                "aborted claim cleanup cannot establish custody while a conflicting Sandbox exists"
            )))),
            Some("descendant") => assert!(matches!(
                actual,
                Err(AbortedClaimError::Unavailable(
                    "aborted claim cleanup cannot establish custody of an unlinked Pod or PVC"
                ))
            )),
            Some("known volume") => {
                assert!(matches!(actual, Ok(AbortedClaimAbsence::StillTerminating)))
            }
            None => assert!(matches!(
                actual,
                Ok(AbortedClaimAbsence::ConfirmedAbsent {
                    observed_claim_uid: None
                })
            )),
            _ => unreachable!(),
        }
        assert_eq!(calls.lock().unwrap().len(), 4);
    }
}

#[tokio::test]
async fn original_claim_is_checkpointed_before_delete() {
    const CLAIM: &str =
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/fixture/sandboxclaims/claim";
    const MEMBER: &str = "/apis/agents.x-k8s.io/v1beta1/namespaces/fixture/sandboxes/claim";
    const POD: &str = "/api/v1/namespaces/fixture/pods/claim";
    const PVC: &str = "/api/v1/namespaces/fixture/persistentvolumeclaims/home-claim";
    for (retained_uid, delete_status, expected) in [
        (
            None,
            None,
            Ok(AbortedClaimAbsence::NeedsCheckpoint(
                AbortedClaimCheckpoint {
                    claim_uid: Some("claim-uid".into()),
                    ..Default::default()
                },
            )),
        ),
        (
            Some("claim-uid"),
            Some(200),
            Ok(AbortedClaimAbsence::StillTerminating),
        ),
        (
            Some("rebound"),
            None,
            Err("aborted SandboxClaim UID mismatch"),
        ),
        (
            Some("claim-uid"),
            Some(404),
            Ok(AbortedClaimAbsence::ConfirmedAbsent {
                observed_claim_uid: Some("claim-uid".into()),
            }),
        ),
        (
            Some("claim-uid"),
            Some(412),
            Err("Kubernetes precondition failed deleting aborted claim; retry"),
        ),
        (Some("claim-uid"), Some(403), Err("provider-403")),
    ] {
        let key = "a".repeat(64);
        let claim = json!({"apiVersion":"extensions.agents.x-k8s.io/v1beta1","kind":"SandboxClaim",
            "metadata":{"name":"claim","namespace":"fixture","uid":"claim-uid","resourceVersion":"7",
                "labels":{"cma/control-plane":"owner"},"annotations":{"cma/pool-claim-key":key}}
        });
        let missing = json!({"apiVersion":"v1","kind":"Status","status":"Failure","code":404,"reason":"NotFound"});
        let mut script = vec![(Method::GET, CLAIM, 200u16, claim.clone())];
        if retained_uid != Some("rebound") {
            script.push((Method::GET, MEMBER, 404, missing.clone()));
        }
        if let Some(status) = delete_status {
            let reply = match status {
                200 => claim,
                404 => missing.clone(),
                412 => {
                    json!({"apiVersion":"v1","kind":"Status","status":"Failure","code":412,"reason":"PreconditionFailed"})
                }
                403 => {
                    json!({"apiVersion":"v1","kind":"Status","status":"Failure","code":403,"reason":"Forbidden"})
                }
                _ => unreachable!(),
            };
            script.push((Method::DELETE, CLAIM, status, reply));
            if status == 404 {
                for path in [MEMBER, MEMBER, POD, PVC] {
                    script.push((Method::GET, path, 404, missing.clone()));
                }
            }
        }
        let calls = Arc::new(Mutex::new(VecDeque::from(script)));
        let observed = calls.clone();
        let service = service_fn(move |request: Request<Body>| {
            let (method, path, status, response) = observed
                .lock()
                .unwrap()
                .pop_front()
                .expect("unexpected provider call");
            async move {
                assert_eq!(request.method(), method);
                assert_eq!(request.uri().path(), path);
                if method == Method::DELETE {
                    let body: Value =
                        serde_json::from_slice(&request.into_body().collect_bytes().await.unwrap())
                            .unwrap();
                    assert_eq!(body["propagationPolicy"], "Foreground");
                    assert_eq!(
                        body["preconditions"],
                        json!({"uid":"claim-uid","resourceVersion":"7"})
                    );
                }
                Ok::<_, Infallible>(
                    Response::builder()
                        .status(status)
                        .body(Body::from(response.to_string().into_bytes()))
                        .unwrap(),
                )
            }
        });
        let client = Client::new(service, "fixture");
        let claims = dynamic(
            client.clone(),
            "extensions.agents.x-k8s.io",
            "v1beta1",
            "SandboxClaim",
            "sandboxclaims",
        );
        let members = dynamic(
            client.clone(),
            "agents.x-k8s.io",
            "v1beta1",
            "Sandbox",
            "sandboxes",
        );
        let pods = dynamic(client.clone(), "", "v1", "Pod", "pods");
        let volumes = Api::namespaced(client, "fixture");
        let cleanup = NativeV2Cleanup {
            claims: &claims,
            members: &members,
            pods: &pods,
            volumes: &volumes,
            namespace: "fixture",
            deployment: "owner",
        };
        let recorded = AbortedClaimCheckpoint {
            claim_uid: retained_uid.map(str::to_owned),
            ..Default::default()
        };
        let actual = cleanup
            .delete_aborted_claim_and_confirm_absent("claim", &key, &recorded)
            .await
            .map_err(|error| match error {
                AbortedClaimError::Rejected(reason) => reason,
                AbortedClaimError::Unavailable(reason) => reason.to_owned(),
                AbortedClaimError::Provider(kube::Error::Api(error)) => {
                    format!("provider-{}", error.code)
                }
                _ => panic!("unexpected cleanup error"),
            });
        assert_eq!(actual, expected.map_err(str::to_owned));
        assert!(calls.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn retained_member_does_not_settle_unlinked_descendants_or_delete_reowned_volume() {
    const CLAIM: &str =
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/fixture/sandboxclaims/claim";
    const MEMBER: &str = "/apis/agents.x-k8s.io/v1beta1/namespaces/fixture/sandboxes/member";
    const POD: &str = "/api/v1/namespaces/fixture/pods/member";
    const PVC: &str = "/api/v1/namespaces/fixture/persistentvolumeclaims/home-member";
    for (keep_pvc, pod_exists, pvc_exists, reowned, expect_delete) in [
        (false, false, true, false, false),
        (true, false, true, true, false),
        (false, true, false, false, false),
        (true, false, true, false, true),
        (false, false, false, false, false),
    ] {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let observed = calls.clone();
        let service = service_fn(move |request: Request<Body>| {
            let method = request.method().clone();
            let path = request.uri().path().to_owned();
            observed
                .lock()
                .unwrap()
                .push((method.clone(), path.clone()));
            let missing = || {
                (
                    404,
                    json!({"apiVersion":"v1","kind":"Status","status":"Failure","code":404,"reason":"NotFound"}),
                )
            };
            let (status, payload) = match (method.clone(), path.as_str()) {
                (Method::GET, CLAIM | MEMBER) => missing(),
                (Method::GET, POD) if pod_exists => (
                    200,
                    json!({
                        "apiVersion":"v1","kind":"Pod",
                        "metadata":{"name":"member","uid":"ownerless-pod","resourceVersion":"9"}
                    }),
                ),
                (Method::GET, PVC) if pvc_exists => {
                    let mut pvc = json!({
                        "apiVersion":"v1","kind":"PersistentVolumeClaim",
                        "metadata":{"name":"home-member","uid":"original-pvc","resourceVersion":"10"}
                    });
                    if reowned {
                        pvc["metadata"]["ownerReferences"] = json!([{
                            "apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
                            "name":"replacement","uid":"replacement-member"
                        }]);
                    }
                    (200, pvc)
                }
                (Method::GET, POD | PVC) => missing(),
                (Method::DELETE, PVC) if expect_delete => (
                    200,
                    json!({
                        "apiVersion":"v1","kind":"PersistentVolumeClaim",
                        "metadata":{"name":"home-member","uid":"original-pvc","resourceVersion":"10"}
                    }),
                ),
                _ => panic!("unexpected provider call: {method} {path}"),
            };
            async move {
                if method == Method::DELETE {
                    let params: Value =
                        serde_json::from_slice(&request.into_body().collect_bytes().await.unwrap())
                            .unwrap();
                    assert_eq!(params["propagationPolicy"], "Foreground");
                    assert_eq!(
                        params["preconditions"],
                        json!({"uid":"original-pvc","resourceVersion":"10"})
                    );
                }
                Ok::<_, Infallible>(
                    Response::builder()
                        .status(status)
                        .body(Body::from(payload.to_string().into_bytes()))
                        .unwrap(),
                )
            }
        });
        let client = Client::new(service, "fixture");
        let claims = dynamic(
            client.clone(),
            "extensions.agents.x-k8s.io",
            "v1beta1",
            "SandboxClaim",
            "sandboxclaims",
        );
        let members = dynamic(
            client.clone(),
            "agents.x-k8s.io",
            "v1beta1",
            "Sandbox",
            "sandboxes",
        );
        let pods = dynamic(client.clone(), "", "v1", "Pod", "pods");
        let volumes = Api::namespaced(client, "fixture");
        let cleanup = NativeV2Cleanup {
            claims: &claims,
            members: &members,
            pods: &pods,
            volumes: &volumes,
            namespace: "fixture",
            deployment: "owner",
        };
        let recorded = AbortedClaimCheckpoint {
            sandbox_name: Some("member".into()),
            sandbox_uid: Some("original-member".into()),
            pvc_uid: keep_pvc.then(|| "original-pvc".into()),
            ..Default::default()
        };
        let result = cleanup
            .delete_aborted_claim_and_confirm_absent("claim", &"a".repeat(64), &recorded)
            .await;
        if reowned || expect_delete {
            assert!(matches!(result, Ok(AbortedClaimAbsence::StillTerminating)));
        } else if pod_exists || pvc_exists {
            assert!(matches!(
                result,
                Err(AbortedClaimError::Unavailable(
                    "aborted claim cleanup cannot establish custody of an unlinked Pod or PVC"
                ))
            ));
        } else {
            assert!(matches!(
                result,
                Ok(AbortedClaimAbsence::ConfirmedAbsent {
                    observed_claim_uid: None
                })
            ));
        }
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 4 + usize::from(expect_delete));
        assert_eq!(
            calls
                .iter()
                .filter(|(method, _)| *method != Method::GET)
                .count(),
            usize::from(expect_delete)
        );
    }
}

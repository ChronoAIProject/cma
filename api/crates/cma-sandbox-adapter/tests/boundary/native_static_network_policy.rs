use std::{
    collections::VecDeque,
    convert::Infallible,
    sync::{Arc, Mutex},
};

use cma_sandbox_adapter::{
    native_static_network_policy::*,
    static_network_policy_rules::static_network_policy_cache_matches,
    v2_trace::{PoolReconcileTrace, ProviderWrite},
    CreateDisposition,
};
use http::{Method, Request, Response};
use k8s_openapi::api::networking::v1::NetworkPolicy;
use kube::{client::Body, Api, Client, ResourceExt};
use serde_json::json;
use tower::service_fn;

#[test]
fn static_policy_names_retain_the_full_digest_gate() {
    let digest = unrestricted_isolation_profile_sha256();
    assert_eq!(digest.len(), 64);
    assert_eq!(unrestricted_isolation_profile_sha256(), digest);
    assert_eq!(profile_label_value(&digest), Some(&digest[..48]));
    assert_eq!(
        static_network_policy_name(&digest),
        Some(format!("cma-netpol-{}", &digest[..48]))
    );
    for malformed in [&digest[..48], &"x".repeat(64), &"A".repeat(64)] {
        assert!(profile_label_value(malformed).is_none());
        assert!(static_network_policy_name(malformed).is_none());
    }
}

fn desired() -> (NetworkPolicy, String) {
    let sha = "a".repeat(64);
    let desired = desired_static_policy("fixture", "deployment", &sha, &[], &[]).unwrap();
    (desired, sha)
}

#[test]
fn static_policy_admits_only_the_requested_scope_and_rules() {
    let (desired, sha) = desired();
    let mut observed = desired.clone();
    observed.metadata.uid = Some("policy-uid".into());
    observed.metadata.resource_version = Some("0".into());
    observed.spec.as_mut().unwrap().ingress = None;
    observed
        .labels_mut()
        .insert("other".into(), "retained".into());
    observed
        .annotations_mut()
        .insert("other".into(), "retained".into());
    assert!(static_network_policy_matches(&observed, &desired));
    let mut missing_annotation = observed.clone();
    missing_annotation
        .annotations_mut()
        .remove(STATIC_NETPOL_DIGEST_ANNOTATION);
    assert!(!static_network_policy_matches(&missing_annotation, &desired));
    let mut changed_annotation = observed.clone();
    changed_annotation
        .annotations_mut()
        .insert(STATIC_NETPOL_DIGEST_ANNOTATION.into(), "different".into());
    assert!(!static_network_policy_matches(&changed_annotation, &desired));
    assert_eq!(
        static_policy_receipt(&observed, sha.clone()).unwrap(),
        StaticNetworkPolicyReceipt {
            name: observed.name_any(),
            uid: "policy-uid".into(),
            resource_version: "0".into(),
            isolation_profile_sha256: sha.clone(),
        }
    );

    let timestamp = serde_json::from_value(json!("2025-01-01T00:00:00Z")).unwrap();
    observed.metadata.deletion_timestamp = Some(timestamp);
    assert!(!static_network_policy_matches(&observed, &desired));
    let cached = extract_static_policy(
        &observed,
        "fixture",
        "deployment",
        |ingress, egress| {
            assert!(ingress.is_empty() && egress.is_empty());
            Ok("typed policy")
        },
        |_| Ok(sha.clone()),
        |_| Ok(desired.clone()),
        || "drift",
    )
    .unwrap();
    assert!(cached.deleting);
    assert_eq!(cached.policy, "typed policy");
    assert!(static_network_policy_cache_matches(false, true, true));
    assert!(!static_network_policy_cache_matches(true, true, true));
    assert!(!static_network_policy_cache_matches(false, false, false));
    assert!(!static_network_policy_cache_matches(false, false, true));
    assert!(!static_network_policy_cache_matches(false, true, false));

    observed.metadata.deletion_timestamp = None;
    observed.metadata.namespace = Some("other".into());
    assert!(!static_network_policy_matches(&observed, &desired));
    assert!(extract_static_policy(
        &observed,
        "fixture",
        "deployment",
        |_, _| panic!("wrong scope"),
        |_: &()| panic!("wrong scope"),
        |_| panic!("wrong scope"),
        || "scope",
    )
    .is_err());
    observed.metadata.namespace = Some("fixture".into());
    observed.metadata.resource_version = Some(String::new());
    assert!(!static_network_policy_matches(&observed, &desired));
    observed.metadata.resource_version = Some("0".into());
    observed
        .labels_mut()
        .insert(STATIC_NETPOL_LABEL.into(), "wrong".into());
    assert!(!static_network_policy_matches(&observed, &desired));
    observed
        .labels_mut()
        .insert(STATIC_NETPOL_LABEL.into(), sha[..48].into());
    let mut drift = observed.clone();
    drift.spec.as_mut().unwrap().pod_selector =
        serde_json::from_value(json!({"matchLabels":{"wrong":"selector"}})).unwrap();
    assert!(!static_network_policy_matches(&drift, &desired));
    let mut drift = observed.clone();
    drift.spec.as_mut().unwrap().ingress = Some(serde_json::from_value(json!([{}])).unwrap());
    assert!(!static_network_policy_matches(&drift, &desired));
    let mut drift = observed.clone();
    drift.spec.as_mut().unwrap().egress = Some(serde_json::from_value(json!([{}])).unwrap());
    assert!(!static_network_policy_matches(&drift, &desired));
    observed.spec.as_mut().unwrap().policy_types = Some(vec!["Ingress".into()]);
    assert!(!static_network_policy_matches(&observed, &desired));
}

#[test]
fn cached_static_policy_compares_both_original_rule_lists() {
    let ingress = serde_json::from_value(json!([
        {"ports":[{"port":8080}]}, {"ports":[{"port":8443}]}
    ]))
    .unwrap();
    let egress = serde_json::from_value(json!([
        {"ports":[{"port":53}]}, {"ports":[{"port":443}]}
    ]))
    .unwrap();
    let mut changed_ingress: Vec<_> = ingress;
    let original_ingress = changed_ingress.clone();
    changed_ingress.reverse();
    let mut changed_egress: Vec<_> = egress;
    let original_egress = changed_egress.clone();
    changed_egress.reverse();

    assert!(cached_static_policy_rules_match(
        false,
        &original_ingress,
        &original_egress,
        &original_ingress,
        &original_egress
    ));
    assert!(!cached_static_policy_rules_match(
        false,
        &changed_ingress,
        &original_egress,
        &original_ingress,
        &original_egress
    ));
    assert!(!cached_static_policy_rules_match(
        false,
        &original_ingress,
        &changed_egress,
        &original_ingress,
        &original_egress
    ));
    assert!(!cached_static_policy_rules_match(
        true,
        &original_ingress,
        &original_egress,
        &original_ingress,
        &original_egress
    ));
}

#[tokio::test]
async fn static_policy_sends_once_and_reads_back_after_refusal() {
    for (requests, outcome, expected, attempted, unanswered) in [
        (vec![(Method::GET, 200u16)], None, Ok(()), 0, 0),
        (
            vec![(Method::GET, 404), (Method::POST, 201)],
            Some(CreateDisposition::Applied),
            Ok(()),
            1,
            0,
        ),
        (
            vec![(Method::GET, 404), (Method::POST, 504), (Method::GET, 200)],
            Some(CreateDisposition::Unanswered),
            Ok(()),
            1,
            1,
        ),
        (
            vec![(Method::GET, 404), (Method::POST, 409), (Method::GET, 404)],
            Some(CreateDisposition::Refused),
            Err(409),
            1,
            0,
        ),
        (
            vec![(Method::GET, 404), (Method::POST, 409), (Method::GET, 503)],
            Some(CreateDisposition::Refused),
            Err(503),
            1,
            0,
        ),
    ] {
        let pending = Arc::new(Mutex::new(VecDeque::from(requests)));
        let observed = pending.clone();
        let (desired, _) = desired();
        let mut actual = desired.clone();
        actual.metadata.uid = Some("policy-uid".into());
        actual.metadata.resource_version = Some("9".into());
        let recorded = actual.clone();
        let expected_name = desired.name_any();
        let client = Client::new(
            service_fn(move |request: Request<Body>| {
                let (method, code) = observed
                    .lock()
                    .unwrap()
                    .pop_front()
                    .expect("unexpected provider request");
                let name = expected_name.clone();
                let actual = recorded.clone();
                async move {
                    assert_eq!(request.method(), method);
                    let path = "/apis/networking.k8s.io/v1/namespaces/fixture/networkpolicies";
                    if method == Method::GET {
                        assert_eq!(request.uri().path(), format!("{path}/{name}"));
                    } else {
                        assert_eq!(request.uri().path(), path);
                        let sent: NetworkPolicy = serde_json::from_slice(
                            &request.into_body().collect_bytes().await.unwrap(),
                        )
                        .unwrap();
                        assert_eq!(sent.name_any(), name);
                        assert_eq!(sent.spec, actual.spec);
                    }
                    let payload = if matches!(code, 200 | 201) {
                        serde_json::to_value(actual).unwrap()
                    } else {
                        json!({"apiVersion":"v1","kind":"Status","status":"Failure","code":code,
                           "reason":if code == 404 { "NotFound" } else { "Fixture" },"message":"fixture"})
                    };
                    Ok::<_, Infallible>(
                        Response::builder()
                            .status(code)
                            .body(Body::from(payload.to_string().into_bytes()))
                            .unwrap(),
                    )
                }
            }),
            "fixture",
        );
        let policies = Api::namespaced(client, "fixture");
        let mut trace = PoolReconcileTrace::default();
        let result = ensure_named_static_policy(&policies, &desired, &mut trace, |_| {
            outcome.expect("no POST")
        })
        .await
        .map(|actual| assert_eq!(actual.metadata.uid.as_deref(), Some("policy-uid")))
        .map_err(|error| match error {
            StaticPolicyProviderError::Provider(kube::Error::Api(status)) => status.code,
            _ => panic!("unexpected provider error"),
        });
        assert_eq!(result, expected);
        assert_eq!(
            trace.writes_attempted,
            vec![ProviderWrite::NetworkPolicyCreate; attempted]
        );
        assert_eq!(
            trace.creates_unanswered,
            vec![ProviderWrite::NetworkPolicyCreate; unanswered]
        );
        assert!(pending.lock().unwrap().is_empty());
    }
}

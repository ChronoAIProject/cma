use cma_sandbox_adapter::{native_pool_write, scheduling_classes, NATIVE_POOL_API_VERSION};
use http::{Method, Request};

#[path = "boundary/cleanup_watch.rs"]
mod cleanup_watch;

#[test]
fn pool_trace_retains_attempt_order_and_unanswered_tail() {
    use cma_sandbox_adapter::{PoolReconcileTrace, PoolWriteDecision, ProviderWrite::*};

    let mut trace = PoolReconcileTrace::default();
    assert_eq!(trace.writes_label(), "none");
    let decision = PoolWriteDecision::Unchanged {
        pool_uid: Some("retained".into()),
    };
    trace.pool = Some(decision.clone());

    let status = |code| -> Result<(), kube::Error> {
        Err(kube::Error::Api(Box::new(
            kube::core::Status::failure("provider response", "Fixture").with_code(code),
        )))
    };
    trace.create_sent(NetworkPolicyCreate);
    trace.create_answered(NetworkPolicyCreate, &status(408));
    trace.create_sent(TemplateCreate);
    trace.create_answered(TemplateCreate, &status(503));
    trace.create_answered::<()>(
        TemplateCreate,
        &Err(kube::Error::Service(
            std::io::Error::other("reply lost").into(),
        )),
    );
    trace.create_answered(NetworkPolicyCreate, &Ok(()));
    assert_eq!(
        trace.creates_unanswered,
        [NetworkPolicyCreate, TemplateCreate]
    );
    trace.create_answered(TemplateCreate, &status(499));
    trace.create_sent(PoolCreate);
    trace.create_answered(PoolCreate, &Ok(()));
    trace.writes_attempted.push(PoolPatch);

    assert_eq!(trace.creates_unanswered, [NetworkPolicyCreate]);
    assert_eq!(
        trace.writes_attempted,
        [NetworkPolicyCreate, TemplateCreate, PoolCreate, PoolPatch]
    );
    assert_eq!(
        trace.writes_label(),
        "networkpolicy_create,template_create,pool_create,pool_patch"
    );
    assert_eq!(trace.pool, Some(decision));
}

#[test]
fn pool_trace_preserves_refusal_evidence_and_priority() {
    use cma_sandbox_adapter::PoolWriteDecision;

    let uid = Some("pool-original".to_owned());
    let deleting = PoolWriteDecision::refusal(uid.clone(), true, 7, Some(11)).unwrap();
    assert_eq!(
        deleting,
        PoolWriteDecision::RefusedDeleting {
            pool_uid: uid.clone()
        }
    );
    assert_eq!(deleting.as_str(), "refused_deleting");
    assert_eq!(deleting.observed_fence(), None);
    assert_eq!(deleting.pool_uid(), Some("pool-original"));

    let stale = PoolWriteDecision::refusal(uid.clone(), false, 7, Some(11)).unwrap();
    assert_eq!(
        stale,
        PoolWriteDecision::RefusedStaleFence {
            pool_uid: uid.clone(),
            held_fence: 7,
            observed_fence: 11,
        }
    );
    assert_eq!(stale.as_str(), "refused_stale_fence");
    assert_eq!(stale.observed_fence(), Some(11));
    assert_eq!(stale.pool_uid(), Some("pool-original"));
    for observed in [None, Some(6), Some(7)] {
        assert_eq!(
            PoolWriteDecision::refusal(uid.clone(), false, 7, observed),
            None
        );
    }
    assert_eq!(
        PoolWriteDecision::Unchanged { pool_uid: None }.as_str(),
        "unchanged"
    );
    let written = PoolWriteDecision::Written { pool_uid: uid };
    assert_eq!(written.as_str(), "written");
    assert_eq!(written.pool_uid(), Some("pool-original"));
    assert_eq!(written.observed_fence(), None);
}

#[test]
fn native_retirement_rejects_foreign_and_changed_definitions_in_order() {
    use cma_sandbox_adapter::{
        verify_retirement_definition, ObservedRetirementDefinition, RetirementDefinition,
        RetirementDefinitionRefusal,
    };

    let retained = |uid| RetirementDefinition {
        namespace: "test",
        deployment: "owner",
        uid,
        kind: "SandboxWarmPool",
        config_digest: "digest",
    };
    let observed = |namespace, deployment, uid, kind, digest| ObservedRetirementDefinition {
        namespace,
        deployment,
        uid,
        kind,
        config_digest: digest,
    };
    for (observed, expected) in [
        (
            observed(Some("foreign"), Some("owner"), None, None, None),
            RetirementDefinitionRefusal::ForeignDeployment,
        ),
        (
            observed(Some("test"), None, None, None, None),
            RetirementDefinitionRefusal::ForeignDeployment,
        ),
        (
            observed(Some("test"), Some("owner"), Some("changed"), None, None),
            RetirementDefinitionRefusal::BindingUidMismatch,
        ),
        (
            observed(
                Some("test"),
                Some("owner"),
                Some("uid"),
                Some("SandboxTemplate"),
                Some("digest"),
            ),
            RetirementDefinitionRefusal::ChangedDefinition,
        ),
        (
            observed(
                Some("test"),
                Some("owner"),
                Some("uid"),
                Some("SandboxWarmPool"),
                Some("changed"),
            ),
            RetirementDefinitionRefusal::ChangedDefinition,
        ),
    ] {
        assert_eq!(
            verify_retirement_definition(observed, retained(Some("uid"))),
            Err(expected)
        );
    }
    assert_eq!(
        verify_retirement_definition(
            observed(
                Some("test"),
                Some("owner"),
                None,
                Some("SandboxWarmPool"),
                Some("digest")
            ),
            retained(None),
        ),
        Ok(())
    );
}

#[test]
fn native_claim_checks_distinguish_each_authority_field() {
    use cma_sandbox_adapter::{aborted_claim_matches, different_claim_controller};

    let admit = |namespace, owner, key| {
        aborted_claim_matches(namespace, owner, key, "test", "owner", "key")
    };
    assert!(admit(Some("test"), Some("owner"), Some("key")));
    assert!(!admit(Some("foreign"), Some("owner"), Some("key")));
    assert!(!admit(Some("test"), Some("foreign"), Some("key")));
    assert!(!admit(Some("test"), Some("owner"), Some("foreign")));
    assert!(!admit(Some("test"), Some("owner"), None));

    let version = "extensions.agents.x-k8s.io/v1beta1";
    let conflict = |version, kind, controller, uid| {
        different_claim_controller(version, kind, controller, uid, "retained")
    };
    assert!(conflict(version, "SandboxClaim", Some(true), "different"));
    assert!(!conflict(version, "SandboxClaim", Some(true), "retained"));
    assert!(!conflict(version, "SandboxClaim", Some(true), ""));
    assert!(!conflict(version, "SandboxClaim", Some(false), "different"));
    assert!(!conflict(version, "Sandbox", Some(true), "different"));
    assert!(!conflict(
        "agents.x-k8s.io/v1beta1",
        "SandboxClaim",
        Some(true),
        "different"
    ));
}

#[test]
fn claim_member_authority_requires_live_identity_and_one_exact_controller() {
    use cma_sandbox_adapter::{claim_member_owned, ClaimMemberIdentity};
    use kube::api::DynamicObject;
    use serde_json::{json, Value};

    let member = json!({
        "apiVersion": "agents.x-k8s.io/v1beta1",
        "kind": "Sandbox",
        "metadata": {
            "namespace": "test",
            "name": "member",
            "uid": "member-uid",
            "resourceVersion": "16",
            "ownerReferences": [{
                "apiVersion": "extensions.agents.x-k8s.io/v1beta1",
                "kind": "SandboxClaim",
                "controller": true,
                "name": "claim",
                "uid": "claim-uid"
            }]
        }
    });
    let accepted = |value: Value| {
        let member: DynamicObject = serde_json::from_value(value).unwrap();
        claim_member_owned(
            &member,
            ClaimMemberIdentity {
                namespace: "test",
                member_name: Some("member"),
                claim_name: "claim",
                claim_uid: "claim-uid",
            },
        )
    };
    assert!(accepted(member.clone()));
    for (path, wrong) in [
        ("/metadata/namespace", json!("foreign")),
        ("/metadata/name", json!("another-member")),
        ("/metadata/uid", Value::Null),
        ("/metadata/resourceVersion", json!("")),
        (
            "/metadata/ownerReferences/0/apiVersion",
            json!("agents.x-k8s.io/v1beta1"),
        ),
        ("/metadata/ownerReferences/0/kind", json!("Sandbox")),
        ("/metadata/ownerReferences/0/controller", json!(false)),
        ("/metadata/ownerReferences/0/name", json!("another-claim")),
        ("/metadata/ownerReferences/0/uid", json!("another-uid")),
        ("/metadata/ownerReferences", json!([])),
    ] {
        let mut observed = member.clone();
        *observed.pointer_mut(path).unwrap() = wrong;
        assert!(!accepted(observed), "{path}");
    }
    let mut terminating = member.clone();
    terminating["metadata"]["deletionTimestamp"] = json!("2030-01-01T00:00:45Z");
    assert!(!accepted(terminating));
    let mut multiple = member.clone();
    multiple["metadata"]["ownerReferences"] = json!([
        member["metadata"]["ownerReferences"][0].clone(),
        member["metadata"]["ownerReferences"][0].clone(),
    ]);
    assert!(!accepted(multiple));
}

#[tokio::test]
async fn kube_census_keeps_raw_resource_and_verb_rules() {
    use cma_sandbox_adapter::kube_requests::{initialize, KubeRequestLayer};
    use metrics_exporter_prometheus::PrometheusBuilder;
    use std::convert::Infallible;
    use tower::{service_fn, Layer, ServiceExt};

    let recorder = PrometheusBuilder::new().build_recorder();
    let _local = metrics::set_default_local_recorder(&recorder);
    initialize();
    for (method, path) in [
        (
            Method::GET,
            "/proxy/apis/group/v1/namespaces/test/pods/name/log?watch=false",
        ),
        (
            Method::DELETE,
            "/prefix/api/v1/namespaces/test/pods?watch=true",
        ),
        (Method::GET, "/api/v1/po.ds"),
        (Method::GET, "/api/v1/PoDs"),
        (
            Method::GET,
            "/prefix/apis/group/api/v1/namespaces/test/pods",
        ),
        (Method::HEAD, "/api/v1/pods?watch=1"),
    ] {
        let transport = KubeRequestLayer.layer(service_fn(|_: Request<()>| async {
            Ok::<(), Infallible>(())
        }));
        transport
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .body(())
                    .unwrap(),
            )
            .await
            .unwrap();
    }
    let scrape = recorder.handle().render();
    for row in [
        "cma_kube_requests_total{verb=\"get\",resource=\"pods/log\",scope=\"namespace\"} 1",
        "cma_kube_requests_total{verb=\"deletecollection\",resource=\"pods\",scope=\"namespace\"} 1",
        "cma_kube_requests_total{verb=\"list\",resource=\"po.ds\",scope=\"cluster\"} 1",
        "cma_kube_requests_total{verb=\"list\",resource=\"other\",scope=\"cluster\"} 1",
        "cma_kube_requests_total{verb=\"get\",resource=\"v1/test\",scope=\"cluster\"} 1",
        "cma_kube_requests_total{verb=\"watch\",resource=\"pods\",scope=\"cluster\"} 1",
        "cma_kube_requests_total{verb=\"watch\",resource=\"networkpolicies\",scope=\"namespace\"} 0",
    ] {
        assert!(scrape.contains(row), "{row}\n{scrape}");
    }
}

#[test]
fn fenced_delete_preserves_exact_preconditions_and_refusal_order() {
    use cma_sandbox_adapter::{fenced_delete_params, DeleteFenceRefusal};
    use kube::api::PropagationPolicy;

    for (uid, version, refusal) in [
        (None, None, DeleteFenceRefusal::MissingUid),
        (Some(""), None, DeleteFenceRefusal::MissingUid),
        (None, Some("418"), DeleteFenceRefusal::MissingUid),
        (
            Some("pod-a"),
            None,
            DeleteFenceRefusal::MissingResourceVersion,
        ),
        (
            Some("pod-a"),
            Some(""),
            DeleteFenceRefusal::MissingResourceVersion,
        ),
    ] {
        assert_eq!(
            fenced_delete_params(uid.map(str::to_owned), version.map(str::to_owned)).unwrap_err(),
            refusal
        );
    }
    let selected = fenced_delete_params(Some("pod-a".into()), Some("00418".into())).unwrap();
    assert_eq!(
        selected.propagation_policy,
        Some(PropagationPolicy::Foreground)
    );
    assert_eq!(selected.grace_period_seconds, None);
    let preconditions = selected.preconditions.unwrap();
    assert_eq!(preconditions.uid.as_deref(), Some("pod-a"));
    assert_eq!(preconditions.resource_version.as_deref(), Some("00418"));
}

#[tokio::test]
async fn fenced_delete_http_replay_keeps_the_observed_preconditions() {
    use cma_sandbox_adapter::{fenced_delete_params, kube_requests::KubeRequestLayer};
    use http::Response;
    use k8s_openapi::api::core::v1::Pod;
    use kube::{client::Body, Api, Client};
    use serde_json::{json, Value};
    use std::io;
    use std::sync::{Arc, Mutex};
    use tower::{service_fn, Layer};

    let requests = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&requests);
    let transport = service_fn(move |request: Request<Body>| {
        let recorded = Arc::clone(&recorded);
        async move {
            assert_eq!(request.method(), Method::DELETE);
            assert_eq!(request.uri().path(), "/api/v1/namespaces/test/pods/member");
            let body = request.into_body().collect_bytes().await.unwrap();
            let delete = serde_json::from_slice::<Value>(&body).unwrap();
            let count = {
                let mut recorded = recorded.lock().unwrap();
                recorded.push(delete);
                recorded.len()
            };
            if count == 1 {
                return Err(io::Error::new(io::ErrorKind::ConnectionReset, "reply lost"));
            }
            Ok(Response::builder()
                .status(404)
                .header("content-type", "application/json")
                .body(Body::from(br#"{"apiVersion":"v1","kind":"Status","status":"Failure","code":404,"reason":"NotFound","message":"member was deleted"}"#.to_vec()))
                .unwrap())
        }
    });
    let client = Client::new(KubeRequestLayer.layer(transport), "test");
    let pods = Api::<Pod>::namespaced(client, "test");
    let params = fenced_delete_params(Some("pod-uid".into()), Some("0418".into())).unwrap();

    assert!(matches!(
        pods.delete("member", &params).await,
        Err(kube::Error::Service(_))
    ));
    assert!(
        matches!(pods.delete("member", &params).await, Err(kube::Error::Api(error)) if error.code == 404)
    );
    let expected = json!({
        "propagationPolicy": "Foreground",
        "preconditions": {"uid": "pod-uid", "resourceVersion": "0418"}
    });
    assert_eq!(*requests.lock().unwrap(), vec![expected.clone(), expected]);
}

fn observed_retiring_pod() -> serde_json::Value {
    serde_json::json!({
        "apiVersion": "v1",
        "kind": "Pod",
        "metadata": {
            "name": "member",
            "namespace": "test",
            "uid": "pod-uid",
            "resourceVersion": "0418",
            "ownerReferences": [{
                "apiVersion": "agents.x-k8s.io/v1beta1",
                "kind": "Sandbox",
                "name": "member",
                "uid": "member-uid",
                "controller": true
            }]
        },
        "spec": {
            "containers": [{"name": "runtime", "command": ["/supervisor"]}],
            "terminationGracePeriodSeconds": 16
        }
    })
}

#[test]
fn retiring_pod_stop_refuses_altered_runtime_shape() {
    use cma_sandbox_adapter::{retiring_pod_delete_params, DeleteFenceRefusal};
    use kube::api::DynamicObject;
    use serde_json::{json, Value};

    let shape = |pod: Value| {
        let pod = serde_json::from_value::<DynamicObject>(pod).unwrap();
        retiring_pod_delete_params(&pod, "test", "member", "member-uid", "/supervisor", || {
            panic!("a Pod without a stop deadline does not read the clock")
        })
    };
    assert!(shape(observed_retiring_pod()).unwrap().is_some());
    for (path, replacement) in [
        ("/spec/containers/0/name", json!("other")),
        ("/spec/containers/0/command/0", json!("/wrapper")),
        (
            "/spec/containers",
            json!([{"name":"runtime","command":["/supervisor"]},{"name":"sidecar"}]),
        ),
        (
            "/spec/containers/0",
            json!({"name":"runtime","command":["/supervisor"],"lifecycle":{}}),
        ),
        ("/spec/terminationGracePeriodSeconds", json!(15)),
        ("/spec/terminationGracePeriodSeconds", json!(-1)),
        ("/spec/terminationGracePeriodSeconds", json!("31")),
    ] {
        let mut pod = observed_retiring_pod();
        *pod.pointer_mut(path).unwrap() = replacement;
        assert!(shape(pod).unwrap().is_none(), "{path}");
    }
    for (key, value) in [
        ("hostPID", json!(true)),
        ("shareProcessNamespace", json!(true)),
        ("initContainers", json!([{"restartPolicy":"Always"}])),
        ("initContainers", json!([{"lifecycle":{"preStop":{}}}])),
    ] {
        let mut pod = observed_retiring_pod();
        pod["spec"][key] = value;
        assert!(shape(pod).unwrap().is_none(), "{key}");
    }
    let mut unversioned = observed_retiring_pod();
    unversioned["metadata"]["resourceVersion"] = Value::Null;
    assert_eq!(
        shape(unversioned).unwrap_err(),
        DeleteFenceRefusal::MissingResourceVersion
    );
}

#[tokio::test]
async fn retiring_pod_http_replay_requires_owner_and_keeps_fence() {
    use cma_sandbox_adapter::retiring_pod_delete_params;
    use http::Response;
    use k8s_openapi::api::core::v1::Pod;
    use kube::{
        api::{ApiResource, DynamicObject},
        client::Body,
        Api, Client,
    };
    use serde_json::{json, Value};
    use std::io;
    use std::sync::{Arc, Mutex};
    use tower::service_fn;

    let requests = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&requests);
    let transport = service_fn(move |request: Request<Body>| {
        let recorded = Arc::clone(&recorded);
        async move {
            assert_eq!(request.uri().path(), "/api/v1/namespaces/test/pods/member");
            let method = request.method().clone();
            let bytes = request.into_body().collect_bytes().await.unwrap();
            let body =
                (!bytes.is_empty()).then(|| serde_json::from_slice::<Value>(&bytes).unwrap());
            let index = {
                let mut ledger = recorded.lock().unwrap();
                ledger.push((method.clone(), body));
                ledger.len()
            };
            let mut object = observed_retiring_pod();
            object["metadata"]["deletionTimestamp"] = json!("2030-01-01T00:00:45Z");
            object["metadata"]["deletionGracePeriodSeconds"] = json!(60);
            let (status, payload) = match (index, method) {
                (1, Method::GET) => {
                    object["metadata"]["ownerReferences"][0]["uid"] = json!("foreign-member");
                    (200, object)
                }
                (2 | 4, Method::GET) => (200, object),
                (3, Method::DELETE) => {
                    return Err(io::Error::new(io::ErrorKind::ConnectionReset, "reply lost"));
                }
                (5, Method::DELETE) => (
                    404,
                    json!({
                        "apiVersion":"v1","kind":"Status","status":"Failure","code":404,
                        "reason":"NotFound","message":"member was deleted"
                    }),
                ),
                _ => panic!("unexpected Kubernetes request {index}"),
            };
            Ok(Response::builder()
                .status(status)
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&payload).unwrap()))
                .unwrap())
        }
    });
    let client = Client::new(transport, "test");
    let pods =
        Api::<DynamicObject>::namespaced_with(client, "test", &ApiResource::erase::<Pod>(&()));
    let foreign = pods.get("member").await.unwrap();
    assert!(retiring_pod_delete_params(
        &foreign,
        "test",
        "member",
        "member-uid",
        "/supervisor",
        || { panic!("a foreign Pod cannot reach the stop clock") }
    )
    .unwrap()
    .is_none());

    for attempt in 1..=2 {
        let pod = pods.get("member").await.unwrap();
        let deadline = pod
            .metadata
            .deletion_timestamp
            .as_ref()
            .unwrap()
            .0
            .as_second();
        let params =
            retiring_pod_delete_params(&pod, "test", "member", "member-uid", "/supervisor", || {
                deadline - 16
            })
            .unwrap()
            .unwrap();
        let error = pods.delete("member", &params).await.unwrap_err();
        if attempt == 1 {
            assert!(matches!(error, kube::Error::Service(_)));
        } else {
            assert!(matches!(error, kube::Error::Api(error) if error.code == 404));
        }
    }
    let expected = json!({
        "gracePeriodSeconds": 15,
        "propagationPolicy": "Foreground",
        "preconditions": {"uid":"pod-uid","resourceVersion":"0418"}
    });
    assert_eq!(
        *requests.lock().unwrap(),
        vec![
            (Method::GET, None),
            (Method::GET, None),
            (Method::DELETE, Some(expected.clone())),
            (Method::GET, None),
            (Method::DELETE, Some(expected)),
        ],
    );
}

#[test]
fn retiring_pod_requires_the_exact_recorded_member() {
    use cma_sandbox_adapter::{retiring_pod_matches, RetiringPodOwner};

    let owner = || RetiringPodOwner {
        controller: Some(true),
        api_version: "agents.x-k8s.io/v1beta1",
        kind: "Sandbox",
        name: "member",
        uid: "member-uid",
    };
    let matches = |namespace, pod_name, reference| {
        retiring_pod_matches(
            namespace,
            pod_name,
            reference,
            "test",
            "member",
            "member-uid",
        )
    };
    assert!(matches(Some("test"), "member", Some(owner())));
    assert!(!matches(None, "member", Some(owner())));
    assert!(!matches(Some("foreign"), "member", Some(owner())));
    assert!(!matches(Some("test"), "foreign", Some(owner())));
    assert!(!matches(Some("test"), "member", None));
    for wrong in [
        RetiringPodOwner {
            controller: None,
            ..owner()
        },
        RetiringPodOwner {
            controller: Some(false),
            ..owner()
        },
        RetiringPodOwner {
            api_version: "agents.x-k8s.io/v1beta2",
            ..owner()
        },
        RetiringPodOwner {
            kind: "Pod",
            ..owner()
        },
        RetiringPodOwner {
            name: "foreign",
            ..owner()
        },
        RetiringPodOwner {
            uid: "previous-member-uid",
            ..owner()
        },
    ] {
        assert!(!matches(Some("test"), "member", Some(wrong)));
    }
}

#[test]
fn retiring_stop_only_advances_a_longer_deadline() {
    use cma_sandbox_adapter::retiring_stop_advances;

    assert!(retiring_stop_advances(116, 100, Some(16)));
    assert!(!retiring_stop_advances(115, 100, Some(16)));
    assert!(!retiring_stop_advances(116, 100, Some(15)));
    assert!(!retiring_stop_advances(116, 100, None));
    assert!(!retiring_stop_advances(99, 100, Some(90)));
    assert!(retiring_stop_advances(i64::MAX, i64::MIN, Some(31)));
}

#[test]
fn names_every_recognized_scheduler_reason() {
    for (message, expected) in [
        ("Insufficient cpu", "cpu"),
        ("Insufficient memory", "memory"),
        ("node(s) had volume node affinity conflict", "volume"),
        ("pod has unbound immediate PersistentVolumeClaims", "volume"),
        (
            "node(s) didn't find available persistent volumes to bind",
            "volume",
        ),
        ("node(s) did not have enough free storage", "volume"),
        ("node(s) exceed max volume count", "volume"),
        (
            r#"persistentvolumeclaim "fixture-home" not found"#,
            "volume",
        ),
        (
            r#"persistentvolumeclaim "fixture-home" is being deleted"#,
            "volume",
        ),
        (
            "node(s) didn't match Pod's node affinity/selector",
            "placement",
        ),
        (
            "node(s) didn't match pod topology spread constraints",
            "placement",
        ),
        ("node(s) didn't match pod affinity rules", "placement"),
        ("node(s) didn't match pod anti-affinity rules", "placement"),
        (
            "node(s) didn't satisfy existing pods anti-affinity rules",
            "placement",
        ),
        ("node(s) were unschedulable", "placement"),
        (
            "node(s) didn't have free ports for the requested pod ports",
            "placement",
        ),
        ("no nodes available to schedule pods", "placement"),
        (
            "node(s) had untolerated taint {fixture-key: fixture-value}",
            "placement",
        ),
        ("exceeded quota: fixture-quota", "quota"),
    ] {
        let (other_reason, other_class) = if expected == "cpu" {
            ("Insufficient memory", "memory")
        } else {
            ("Insufficient cpu", "cpu")
        };
        assert_eq!(
            scheduling_classes(message).as_slice(),
            &[expected],
            "{message}"
        );
        let duplicate = format!("1 {message}, 2 {message}");
        let got: Vec<&'static str> = scheduling_classes(&duplicate);
        assert_eq!(got, [expected], "{duplicate}");
        let early = format!("1 {message}, 2 {other_reason}");
        let got = scheduling_classes(&early);
        assert_eq!(got, [expected, other_class], "{early}");
        let late = format!("2 {other_reason}, 1 {message}");
        let got = scheduling_classes(&late);
        assert_eq!(got, [other_class, expected], "{late}");
    }
    for exact in [
        "Insufficient cpu",
        "Insufficient memory",
        "node(s) had volume node affinity conflict",
        "pod has unbound immediate PersistentVolumeClaims",
        "node(s) didn't find available persistent volumes to bind",
        "node(s) did not have enough free storage",
        "node(s) exceed max volume count",
        "node(s) didn't match Pod's node affinity/selector",
        "node(s) didn't match pod topology spread constraints",
        "node(s) didn't match pod affinity rules",
        "node(s) didn't match pod anti-affinity rules",
        "node(s) didn't satisfy existing pods anti-affinity rules",
        "node(s) were unschedulable",
        "node(s) didn't have free ports for the requested pod ports",
        "no nodes available to schedule pods",
    ] {
        let extra = format!("prefix {exact}");
        assert!(scheduling_classes(&extra).is_empty(), "{extra}");
        let extra = format!("{exact} extra");
        assert!(scheduling_classes(&extra).is_empty(), "{extra}");
    }
    for message in [
        "insufficient cpu",
        "insufficient memory",
        "Node(s) had volume node affinity conflict",
        "pod has unbound immediate persistentvolumeclaims",
        "Node(s) didn't find available persistent volumes to bind",
        "Node(s) did not have enough free storage",
        "Node(s) exceed max volume count",
        "node(s) didn't match pod's node affinity/selector",
        "Node(s) didn't match pod topology spread constraints",
        "Node(s) didn't match pod affinity rules",
        "Node(s) didn't match pod anti-affinity rules",
        "Node(s) didn't satisfy existing pods anti-affinity rules",
        "Node(s) were unschedulable",
        "Node(s) didn't have free ports for the requested pod ports",
        "No nodes available to schedule pods",
    ] {
        assert!(scheduling_classes(message).is_empty(), "{message}");
    }
}

#[test]
fn scheduler_summary_keeps_first_seen_classes_and_ignores_preemption() {
    let message = "0/8 nodes are available: 3 Insufficient memory, 1 node(s) had volume node affinity conflict, 2 Insufficient cpu., 1 Insufficient memory, 1 node(s) exceed max volume count. preemption: 1 exceeded quota: fixture";
    assert_eq!(
        scheduling_classes(message).as_slice(),
        &["memory", "volume", "cpu"]
    );
    assert_eq!(
        scheduling_classes("\t2   Insufficient cpu..., 00 Insufficient memory.  ").as_slice(),
        &["cpu", "memory"]
    );
    let message = concat!(
        "0/4 nodes are available: 18446744073709551616 \u{2003}Insufficient memory..., ",
        "1 Insufficient cpu ., 1 node(s) were unschedulable. preemption: ",
        "2 Insufficient cpu, 1 exceeded quota: fixture"
    );
    assert_eq!(scheduling_classes(message), ["memory", "placement"]);

    let message = "Insufficient memory. preemption:2 Insufficient cpu, exceeded quota: fixture";
    assert_eq!(scheduling_classes(message), ["memory"]);

    let message = "Insufficient memory, Insufficient cpu preemption: fixture";
    assert_eq!(scheduling_classes(message), ["memory"]);

    let message = "0/8 nodes are available late: 3 Insufficient memory, Insufficient cpu";
    assert_eq!(scheduling_classes(message), ["cpu"]);

    let message = "0/2 nodes are available: 2 exceeded quota: fixture-quota, Insufficient memory";
    assert_eq!(scheduling_classes(message), ["quota", "memory"]);
    assert_eq!(
        scheduling_classes("Insufficient cpu,1 Insufficient memory"),
        ["cpu", "memory"]
    );
    assert_eq!(
        scheduling_classes("Insufficient cpu, 2 Insufficient memory, 1 Insufficient memory"),
        ["cpu", "memory"]
    );

    let message = concat!(
        "1 exceeded quota: fixture, Insufficient memory, 3 Insufficient cpu, unknown, ",
        "node(s) were unschedulable, node(s) exceed max volume count, ",
        "no nodes available to schedule pods, 7 exceeded quota: another fixture"
    );
    assert_eq!(
        scheduling_classes(message),
        ["quota", "memory", "cpu", "placement", "volume"]
    );

    let message = "1 Insufficient cpu, 1 Insufficient cpu";
    assert_eq!(scheduling_classes(message), ["cpu"]);

    let message = concat!(
        "1 node(s) had volume node affinity conflict, ",
        "1 node(s) exceed max volume count"
    );
    assert_eq!(scheduling_classes(message), ["volume"]);

    let message = "1 node(s) were unschedulable, 1 no nodes available to schedule pods";
    assert_eq!(scheduling_classes(message), ["placement"]);

    let message = concat!(
        "0/5 nodes are available: 1 Insufficient cpu, 1 Insufficient cpu, ",
        "1 node(s) had volume node affinity conflict"
    );
    assert_eq!(scheduling_classes(message), ["cpu", "volume"]);

    let message = "0/1 nodes are available: 1 Insufficient cpu";
    assert_eq!(scheduling_classes(message), ["cpu"]);

    let message = " nodes are available: 1 Insufficient cpu";
    assert_eq!(scheduling_classes(message), ["cpu"]);

    let message = "3 Insufficient memory";
    assert_eq!(scheduling_classes(message), ["memory"]);

    let message = "Insufficient cpu, Insufficient memory, Insufficient cpu";
    assert_eq!(scheduling_classes(message), ["cpu", "memory"]);

    let message = concat!(
        "Insufficient cpu, Insufficient memory, ",
        "exceeded quota: fixture-a, exceeded quota: fixture-b"
    );
    assert_eq!(scheduling_classes(message), ["cpu", "memory", "quota"]);

    let message = concat!(
        "1 exceeded quota: fixture, Insufficient memory, 3 Insufficient cpu, ",
        "node(s) were unschedulable, node(s) exceed max volume count, ",
        "node(s) did not have enough free storage"
    );
    assert_eq!(
        scheduling_classes(message),
        ["quota", "memory", "cpu", "placement", "volume"]
    );

    let message = ", Insufficient cpu, , Insufficient memory,";
    assert_eq!(scheduling_classes(message), ["cpu", "memory"]);

    let message = concat!(
        "Insufficient cpu. preemption: 1 unknown, Insufficient memory. ",
        "preemption: exceeded quota: fixture"
    );
    assert_eq!(scheduling_classes(message), ["cpu"]);
}

#[test]
fn scheduler_text_outside_the_recognized_grammar_has_no_class() {
    for message in [
        "",
        "insufficient cpu",
        "Insufficient memory on fixture-node",
        "0/8 nodes are ready: 3 Insufficient memory",
        "0/8 nodes are available:\t3 Insufficient memory",
        "-1 Insufficient cpu",
        "２ Insufficient cpu",
        "2\tInsufficient cpu",
        r#"persistentvolumeclaim "fixture-home" was not found"#,
        r#"persistentvolumeclaim "fixture-home" not found on fixture-node"#,
        "node(s) had untolerated taint fixture-key",
        "exceeded quota:fixture-quota",
        "nodes are available: 1 Insufficient cpu",
        "0/8 Nodes are available: 1 Insufficient cpu",
        "2x Insufficient cpu",
        ".Insufficient cpu",
        "1 .Insufficient cpu",
        "Insufficient memory. Preemption: fixture",
        "1 unknown reason. preemption: 1 Insufficient cpu",
        ". preemption: 1 Insufficient cpu",
    ] {
        assert!(scheduling_classes(message).is_empty(), "{message}");
    }
}

#[test]
fn classifies_native_pool_mutations_for_each_method_and_resource() {
    for resource in ["sandboxclaims", "sandboxwarmpools", "sandboxtemplates"] {
        for suffix in ["", "?dryRun=All", "/fixture", "/fixture/status?dryRun=All"] {
            let uri = format!(
                "https://fixture.invalid/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/{resource}{suffix}"
            );
            for (method, expected) in [
                (Method::POST, true),
                (Method::PUT, true),
                (Method::PATCH, true),
                (Method::DELETE, true),
                (Method::GET, false),
                (Method::HEAD, false),
                (Method::OPTIONS, false),
                (Method::TRACE, false),
                (Method::CONNECT, false),
                (Method::from_bytes(b"UPDATE").unwrap(), false),
                (Method::from_bytes(b"patch").unwrap(), false),
                (Method::from_bytes(b"post").unwrap(), false),
                (Method::from_bytes(b"put").unwrap(), false),
                (Method::from_bytes(b"delete").unwrap(), false),
            ] {
                let request = Request::builder()
                    .method(method)
                    .uri(uri.as_str())
                    .body(b"{}")
                    .unwrap();
                assert_eq!(
                    native_pool_write(&request),
                    expected,
                    "{} {uri}",
                    request.method()
                );
            }
        }
    }
}

#[test]
fn excludes_other_provider_routes_and_resource_lookalikes() {
    for uri in [
        "/apis/agents.x-k8s.io/v1beta1/namespaces/test/sandboxes/fixture",
        "/apis/agents.x-k8s.io/v1beta1/namespaces/test/sandboxclaims",
        "/apis/extensions.agents.x-k8s.io/v1beta2/namespaces/test/sandboxclaims",
        "/apis/extensions.agents.x-k8s.io/v1beta1extra/namespaces/test/sandboxclaims",
        "/apis/extensions.agents.x-k8s.io/v1beta1/sandboxclaims",
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test",
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/sandboxclaims/pods",
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/sandboxclaims-extra",
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/SandboxClaims",
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/%73andboxclaims",
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/pods?resource=sandboxclaims",
        "/api/v1/namespaces/test/sandboxclaims",
        "/prefix/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/sandboxclaims",
        "https://fixture.invalid//apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/sandboxclaims",
        "/apis/Extensions.agents.x-k8s.io/v1beta1/namespaces/test/sandboxclaims",
        "/apis/prefix-extensions.agents.x-k8s.io/v1beta1/namespaces/test/sandboxclaims",
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/extra-sandboxclaims",
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/sandboxwarmpools-extra",
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/extra-sandboxwarmpools",
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/SandboxWarmPools",
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/sandboxtemplates-extra",
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/extra-sandboxtemplates",
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/SandboxTemplates",
    ] {
        let request = Request::patch(uri).body(()).unwrap();
        assert!(!native_pool_write(&request), "{uri}");
    }
}

#[test]
fn matches_the_resource_in_the_raw_path_segment() {
    for (path, expected) in [
        ("/namespaces/fixture%2Fextra/sandboxclaims", true),
        ("/namespaces/fixture%2Fsandboxclaims/status", false),
        ("/namespaces/fixture//sandboxclaims", false),
    ] {
        let uri = format!("/apis/extensions.agents.x-k8s.io/v1beta1{path}");
        let request = Request::patch(uri.as_str()).body(()).unwrap();
        assert_eq!(native_pool_write(&request), expected, "{uri}");
    }
}

#[test]
fn keeps_the_pool_api_version_used_for_object_identity() {
    const VERSION: &str = NATIVE_POOL_API_VERSION;
    assert_eq!(VERSION, "extensions.agents.x-k8s.io/v1beta1");
}

#[test]
fn scheduler_reason_patterns_respect_exact_edges() {
    for (message, expected) in [
        (r#"persistentvolumeclaim " not found"#, Some("volume")),
        (
            r#"persistentvolumeclaim "fixture-资源" is being deleted"#,
            Some("volume"),
        ),
        (r#"persistentvolumeclaim"fixture" not found"#, None),
        (r#"persistentvolumeclaim "fixture" not Found"#, None),
        (r#"Persistentvolumeclaim "fixture" not found"#, None),
        ("node(s) had untolerated taint {", Some("placement")),
        ("node(s) had untolerated taint ({", None),
        ("exceeded quota: q", Some("quota")),
        ("exceeded quota: .", Some("quota")),
        ("exceeded quota: ", None),
        ("prefix exceeded quota: fixture", None),
        ("Exceeded quota: fixture", None),
        (r#"persistentvolumeclaim fixture" not found"#, None),
        (r#"persistentvolumeclaim fixture" is being deleted"#, None),
        (r#"prefix persistentvolumeclaim "fixture" not found"#, None),
        (
            r#"prefix persistentvolumeclaim "fixture" is being deleted"#,
            None,
        ),
        (r#"persistentvolumeclaim"fixture" is being deleted"#, None),
        (r#"Persistentvolumeclaim "fixture" is being deleted"#, None),
        (r#"persistentvolumeclaim "fixture is being deleted"#, None),
        (r#"persistentvolumeclaim "fixture" is being Deleted"#, None),
        (
            r#"persistentvolumeclaim "fixture" is being deleted on fixture-node"#,
            None,
        ),
        (r#"persistentvolumeclaim "fixture" not fount"#, None),
        (r#"persistentvolumeclaim "fixture" is being deleter"#, None),
        ("node(s) had untolerated taint ", None),
        ("prefix node(s) had untolerated taint {fixture}", None),
        ("Node(s) had untolerated taint {fixture}", None),
    ] {
        assert_eq!(
            scheduling_classes(message).as_slice(),
            expected.as_slice(),
            "{message}"
        );
    }
    let message = r#"persistentvolumeclaim " is being deleted"#;
    assert_eq!(scheduling_classes(message), ["volume"]);
}

#[test]
fn native_pool_writes_keep_namespace_and_resource_boundaries() {
    for (uri, expected) in [
        (
            "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces//sandboxclaims",
            true,
        ),
        (
            "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/namespaces/sandboxtemplates/status",
            true,
        ),
        (
            "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/sandboxwarmpools",
            false,
        ),
        (
            "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/namespaces/fixture/sandboxclaims",
            false,
        ),
        (
            "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces%2Ftest/sandboxclaims",
            false,
        ),
        (
            "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/sandboxtemplates%2Fstatus",
            false,
        ),
        (
            "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/pods?next=/namespaces/test/sandboxclaims",
            false,
        ),
        (
            "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test?next=/sandboxclaims",
            false,
        ),
    ] {
        let request = Request::delete(uri).body(()).unwrap();
        assert_eq!(native_pool_write(&request), expected, "{uri}");
    }
}

#[tokio::test]
async fn aborted_cleanup_deletes_only_the_retained_descendants() {
    use cma_sandbox_adapter::agent_sandbox::{
        AbortedClaimAbsence, AbortedClaimCheckpoint, AgentSandboxClient, AgentSandboxConfig,
    };
    use http::Response;
    use kube::{Client, client::Body};
    use serde_json::{Value, json};
    use std::io;
    use std::sync::{Arc, Mutex};
    use tower::service_fn;

    #[derive(Default)]
    struct Fixture {
        object: Option<(&'static str, Value)>,
        deletes: Vec<(String, Value)>,
    }

    let checkpoint = AbortedClaimCheckpoint {
        claim_uid: Some("claim-uid".into()),
        sandbox_name: Some("member".into()),
        sandbox_uid: Some("member-uid".into()),
        pvc_uid: Some("pvc-uid".into()),
    };
    let absent = AbortedClaimAbsence::ConfirmedAbsent {
        observed_claim_uid: Some("claim-uid".into()),
    };
    for (path, api_version, kind, name, uid, owner) in [
        (
            "/apis/agents.x-k8s.io/v1beta1/namespaces/test/sandboxes/member",
            "agents.x-k8s.io/v1beta1",
            "Sandbox",
            "member",
            "member-uid",
            json!({
                "apiVersion": "extensions.agents.x-k8s.io/v1beta1",
                "kind": "SandboxClaim", "name": "claim", "uid": "claim-uid"
            }),
        ),
        (
            "/api/v1/namespaces/test/pods/member",
            "v1",
            "Pod",
            "member",
            "pod-uid",
            json!({"apiVersion": "agents.x-k8s.io/v1beta1", "kind": "Sandbox", "name": "member", "uid": "member-uid"}),
        ),
        (
            "/api/v1/namespaces/test/persistentvolumeclaims/home-member",
            "v1",
            "PersistentVolumeClaim",
            "home-member",
            "pvc-uid",
            Value::Null,
        ),
    ] {
        let mut retained = json!({
            "apiVersion": api_version,
            "kind": kind,
            "metadata": {
                "name": name, "namespace": "test", "uid": uid, "resourceVersion": "0082",
                "labels": {"cma/control-plane": "fixture"},
                "ownerReferences": []
            }
        });
        if !owner.is_null() {
            retained["metadata"]["ownerReferences"] = json!([owner]);
        }
        let mut replacement = retained.clone();
        if kind == "Pod" {
            replacement["metadata"]["ownerReferences"][0]["uid"] = json!("foreign-member");
        } else {
            replacement["metadata"]["uid"] = json!("replacement");
        }
        if kind == "PersistentVolumeClaim" {
            replacement["metadata"]["ownerReferences"] = json!([{
                "apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox","name":"member","uid":"member-uid"
            }]);
        }
        let fixture = Arc::new(Mutex::new(Fixture {
            object: Some((path, replacement)),
            ..Fixture::default()
        }));
        let transport = service_fn({
            let fixture = Arc::clone(&fixture);
            move |request: Request<Body>| {
                let fixture = Arc::clone(&fixture);
                async move {
                    let path = request.uri().path().to_owned();
                    let method = request.method().clone();
                    let body = request.into_body().collect_bytes().await.unwrap();
                    let mut state = fixture.lock().unwrap();
                    let not_found = || {
                        (
                            404,
                            json!({
                                "apiVersion":"v1", "kind":"Status", "status":"Failure",
                                "code":404, "reason":"NotFound", "message":"fixture object missing"
                            }),
                        )
                    };
                    let (status, payload) = match method {
                        Method::GET => match &state.object {
                            Some((resource, body)) if *resource == path => (200, body.clone()),
                            _ => not_found(),
                        },
                        Method::DELETE => {
                            let body = serde_json::from_slice(&body).unwrap();
                            state.deletes.push((path, body));
                            if state.deletes.len() == 1 {
                                return Err(io::Error::new(
                                    io::ErrorKind::ConnectionReset,
                                    "reply lost",
                                ));
                            }
                            state.object = None;
                            not_found()
                        }
                        _ => panic!("unexpected Kubernetes method {method}"),
                    };
                    Ok(Response::builder()
                        .status(status)
                        .header("content-type", "application/json")
                        .body(Body::from(serde_json::to_vec(&payload).unwrap()))
                        .unwrap())
                }
            }
        });
        let provider = AgentSandboxClient::new(
            Client::new(transport, "test"),
            AgentSandboxConfig {
                namespace: "test".into(),
                deployment: "fixture".into(),
                runtime_class: None,
                service_account: "fixture".into(),
                image_pull_secrets: vec![],
                template_network_policy: None,
                template_fs_group_change_policy: None,
                native_claim_guard_enabled: false,
                native_resume_placement_enabled: false,
                runtime_startup_breaker_enabled: false,
                control_key: "fixture".repeat(8),
            },
            "fixture",
        )
        .unwrap();
        let claim_key = "a".repeat(64);
        let cleanup = || {
            provider
                .warm_pools()
                .delete_aborted_claim_and_confirm_absent("claim", &claim_key, &checkpoint)
        };
        assert_eq!(cleanup().await.unwrap(), absent);
        assert!(fixture.lock().unwrap().deletes.is_empty());

        fixture.lock().unwrap().object = Some((path, retained));
        assert!(matches!(
            cleanup().await,
            Err(cma_sandbox_adapter::AdapterError::Unavailable(_))
        ));
        assert_eq!(cleanup().await.unwrap(), absent);
        assert_eq!(cleanup().await.unwrap(), absent);
        let preconditions = json!({
            "propagationPolicy": "Foreground",
            "preconditions": {"uid": uid, "resourceVersion": "0082"}
        });
        assert_eq!(
            fixture.lock().unwrap().deletes,
            [
                (path.into(), preconditions.clone()),
                (path.into(), preconditions)
            ],
        );
    }
}

use std::convert::Infallible;

use cma_sandbox_adapter::{
    cleanup_pod_metadata_policy::*,
    native_cleanup_inventory::CleanupInventoryError,
    native_cleanup_pod_metadata::{CleanupPodClaim, CleanupPodObservation, CleanupPodWatch},
    pool_association::PoolAssociation,
};
use http::{Method, Request, Response};
use kube::{client::Body, Client};
use serde_json::json;
use tower::service_fn;

use super::native_cleanup_inventory::dynamic;

#[tokio::test]
async fn pod_watch_requires_the_complete_initial_bookmark() {
    for (pod, marker, version, expected) in [
        (None, Some("true"), "7", Ok("7")),
        (
            None,
            None,
            "7",
            Err("incomplete initial Pod ownership watch"),
        ),
        (
            None,
            Some("false"),
            "7",
            Err("incomplete initial Pod ownership watch"),
        ),
        (
            None,
            Some("true"),
            "0",
            Err("incomplete initial Pod ownership watch"),
        ),
        (
            None,
            Some("true"),
            "",
            Err("incomplete initial Pod ownership watch"),
        ),
        (
            Some(("foreign", "pod", Some("uid"))),
            Some("true"),
            "7",
            Err("incomplete Pod ownership metadata"),
        ),
        (
            Some(("fixture", "pod", None)),
            Some("true"),
            "7",
            Err("incomplete Pod ownership metadata"),
        ),
        (
            Some(("fixture", "pod", Some(""))),
            Some("true"),
            "7",
            Err("incomplete Pod ownership metadata"),
        ),
        (
            Some(("fixture", "", Some("uid"))),
            Some("true"),
            "7",
            Err("incomplete Pod ownership metadata"),
        ),
    ] {
        let mut stream = String::new();
        if let Some((namespace, name, uid)) = pod {
            stream.push_str(
                &json!({
                    "type":"ADDED", "object":{"apiVersion":"v1","kind":"Pod","metadata":{
                        "namespace":namespace,"name":name,"uid":uid
                    }}
                })
                .to_string(),
            );
            stream.push('\n');
        }
        let mut bookmark = json!({
            "type":"BOOKMARK", "object":{"apiVersion":"v1","kind":"Pod","metadata":{
                "resourceVersion":version
            }}
        });
        if let Some(marker) = marker {
            bookmark["object"]["metadata"]["annotations"]["k8s.io/initial-events-end"] =
                json!(marker);
        }
        stream.push_str(&bookmark.to_string());
        stream.push('\n');

        let client = Client::new(
            service_fn(move |request: Request<Body>| {
                assert_eq!(request.method(), Method::GET);
                assert_eq!(request.uri().path(), "/api/v1/namespaces/fixture/pods");
                let query = request.uri().query().unwrap();
                assert!(query.contains("watch=true"), "{query}");
                assert!(query.contains("sendInitialEvents=true"), "{query}");
                let stream = stream.clone();
                async move { Ok::<_, Infallible>(Response::new(Body::from(stream.into_bytes()))) }
            }),
            "fixture",
        );
        let pods = dynamic(client.clone(), "", "v1", "Pod", "pods");
        let members = dynamic(client, "agents.x-k8s.io", "v1beta1", "Sandbox", "sandboxes");
        let watch = CleanupPodWatch {
            pods: &pods,
            members: &members,
            namespace: "fixture",
            pool_name: |_| panic!("no orphan provenance lookup"),
        };
        let claim = CleanupPodClaim {
            name: "claim",
            uid: "claim-uid",
            sandbox_name: Some("assigned"),
            pool: PoolAssociation {
                name: "pool",
                uid: "pool-uid",
                template_name: "template",
                template_uid: "template-uid",
                config_sha256: "fixture",
            },
        };
        let result = watch.observe(Some(claim), std::iter::empty()).await;
        match (expected, result) {
            (Ok(version), Ok(CleanupPodObservation::Absent { pod_list_version })) => {
                assert_eq!(pod_list_version, version);
            }
            (Err(reason), Err(CleanupInventoryError::Unavailable(actual))) => {
                assert_eq!(actual, reason);
            }
            _ => panic!("unexpected Watch result for {pod:?}, {marker:?} and {version:?}"),
        }
    }
}

#[test]
fn pod_ownership_observations_retain_exact_routes() {
    assert!(cleanup_bound_member(Some("member"), "member", true));
    assert!(!cleanup_bound_member(Some("member"), "member", false));
    assert!(!cleanup_bound_member(Some("other"), "member", true));
    assert!(cleanup_foreign_orphan(
        1,
        Some(true),
        "pod",
        "pod",
        true,
        false
    ));
    assert!(cleanup_foreign_orphan(
        1,
        Some(true),
        "pod",
        "pod",
        false,
        true
    ));
    assert!(!cleanup_foreign_orphan(
        2,
        Some(true),
        "pod",
        "pod",
        true,
        true
    ));
    assert!(!cleanup_foreign_orphan(
        1,
        Some(true),
        "pod",
        "other",
        true,
        true
    ));
    assert!(!cleanup_foreign_orphan(1, None, "pod", "pod", true, true));
    assert!(cleanup_parent_matches(
        Some("ns"),
        "ns",
        "pod",
        Some("uid"),
        "pod",
        "uid"
    ));
    assert!(!cleanup_parent_matches(
        Some("other"),
        "ns",
        "pod",
        Some("uid"),
        "pod",
        "uid"
    ));
    assert!(!cleanup_parent_matches(
        Some("ns"),
        "ns",
        "pod",
        Some("other"),
        "pod",
        "uid"
    ));
    assert!(cleanup_foreign_claim("other", "other", "claim", "uid"));
    assert!(!cleanup_foreign_claim("claim", "other", "claim", "uid"));
    assert!(!cleanup_foreign_claim("other", "uid", "claim", "uid"));
    assert!(cleanup_hex(&[b'a'; 48], 48));
    assert!(cleanup_hex(&[b'f'; 52], 52));
    assert!(!cleanup_hex(&[b'a'; 48], 52));
    assert!(!cleanup_hex(&[b'A'; 48], 48));
    assert!(cleanup_pod_claim_match(
        "uid", "Other", "other", "uid", "claim"
    ));
    assert!(cleanup_pod_claim_match(
        "other",
        "SandboxClaim",
        "claim",
        "uid",
        "claim"
    ));
    assert!(!cleanup_pod_claim_match(
        "other", "Other", "claim", "uid", "claim"
    ));
    assert!(cleanup_read_pod_parent(
        "Sandbox",
        b"agents.x-k8s.io/v1beta1"
    ));
    assert!(!cleanup_read_pod_parent("Sandbox", b"agents.x-k8s.io"));
    assert!(!cleanup_read_pod_parent(
        "Other",
        b"agents.x-k8s.io/v1beta1"
    ));
    assert!(cleanup_requires_pod_parent(false, true));
    assert!(!cleanup_requires_pod_parent(true, true));
    assert!(!cleanup_requires_pod_parent(false, false));
}

const POD_PATH: &str = "/api/v1/namespaces/fixture/pods";
const MEMBER_PATH: &str = "/apis/agents.x-k8s.io/v1beta1/namespaces/fixture/sandboxes/";
const CONFIG: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const FOREIGN_CONFIG: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn pod_metadata(name: &str) -> serde_json::Value {
    json!({
        "apiVersion":"v1","kind":"Pod",
        "metadata":{"namespace":"fixture","name":name,"uid":"pod-uid"}
    })
}

fn sandbox_owner(name: &str, uid: &str) -> serde_json::Value {
    json!({
        "apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
        "name":name,"uid":uid,"controller":true
    })
}

fn claim_owner(name: &str, uid: &str) -> serde_json::Value {
    json!({
        "apiVersion":"extensions.agents.x-k8s.io/v1beta1","kind":"SandboxClaim",
        "name":name,"uid":uid,"controller":true
    })
}

async fn scan_one(
    pod: serde_json::Value,
    parent: Option<(&str, Option<serde_json::Value>)>,
    home_recorded: bool,
) -> Result<CleanupPodObservation, CleanupInventoryError> {
    use cma_sandbox_adapter::native_cleanup_pod_metadata::CleanupPodMember;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    let watch_event = json!({"type":"ADDED","object":pod});
    let bookmark = json!({"type":"BOOKMARK","object":{"apiVersion":"v1","kind":"Pod",
        "metadata":{"resourceVersion":"7","annotations":{"k8s.io/initial-events-end":"true"}}}});
    let stream = format!("{watch_event}\n{bookmark}\n");
    let expected = usize::from(parent.is_some());
    let parent = parent.map(|(name, response)| (format!("{MEMBER_PATH}{name}"), response));
    let reads = Arc::new(AtomicUsize::new(0));
    let provider_reads = reads.clone();
    let client = Client::new(
        service_fn(move |request: Request<Body>| {
            assert_eq!(request.method(), Method::GET);
            let path = request.uri().path();
            let call = provider_reads.fetch_add(1, Ordering::SeqCst);
            let reply = if path == POD_PATH {
                assert_eq!(call, 0, "watch must come first");
                Response::new(Body::from(stream.as_bytes().to_vec()))
            } else {
                assert_eq!(call, 1, "only the original parent may be read");
                let (expected_path, response) = parent.as_ref().expect("unexpected Sandbox read");
                assert_eq!(path, expected_path);
                match response {
                Some(value) => Response::new(Body::from(value.to_string().into_bytes())),
                None => Response::builder().status(404).body(Body::from(
                    br#"{"apiVersion":"v1","kind":"Status","status":"Failure","code":404,"reason":"NotFound"}"#.to_vec()
                )).unwrap(),
            }
            };
            async move { Ok::<_, Infallible>(reply) }
        }),
        "fixture",
    );
    let pods = dynamic(client.clone(), "", "v1", "Pod", "pods");
    let members = dynamic(client, "agents.x-k8s.io", "v1beta1", "Sandbox", "sandboxes");
    let watch = CleanupPodWatch {
        pods: &pods,
        members: &members,
        namespace: "fixture",
        pool_name: |config| {
            if config == CONFIG {
                "pool"
            } else {
                "foreign-pool"
            }
            .to_owned()
        },
    };
    let claim = CleanupPodClaim {
        name: "claim",
        uid: "claim-uid",
        sandbox_name: Some("assigned"),
        pool: PoolAssociation {
            name: "pool",
            uid: "pool-uid",
            template_name: "template",
            template_uid: "template-uid",
            config_sha256: CONFIG,
        },
    };
    let result = watch
        .observe(
            Some(claim),
            [
                CleanupPodMember {
                    name: "another-member",
                    uid: "another-uid",
                    home_recorded: true,
                },
                CleanupPodMember {
                    name: "assigned",
                    uid: "member-uid",
                    home_recorded,
                },
            ]
            .into_iter(),
        )
        .await;
    assert_eq!(reads.load(Ordering::SeqCst), 1 + expected);
    result
}

fn assert_foreign(result: Result<CleanupPodObservation, CleanupInventoryError>, expected: bool) {
    if expected {
        assert!(
            matches!(result, Ok(CleanupPodObservation::Absent { pod_list_version }) if pod_list_version == "7")
        );
    } else {
        assert!(matches!(
            result,
            Err(CleanupInventoryError::Unavailable(
                "native Pod parent finality remains uncertain"
            ))
        ));
    }
}

#[tokio::test]
async fn each_retained_pod_signal_holds_the_watch() {
    let mut tracking = pod_metadata("other-pod");
    tracking["metadata"]["labels"]["agents.x-k8s.io/sandbox-name-hash"] =
        json!(cma_sandbox_adapter::pods::name_hash("assigned"));
    let mut claim_label = pod_metadata("other-pod");
    claim_label["metadata"]["labels"]["agents.x-k8s.io/claim-uid"] = json!("claim-uid");
    let mut owner_uid = pod_metadata("other-pod");
    owner_uid["metadata"]["ownerReferences"] = json!([claim_owner("other", "claim-uid")]);
    let mut owner_name = pod_metadata("other-pod");
    owner_name["metadata"]["ownerReferences"] = json!([claim_owner("claim", "other-uid")]);
    let mut member_uid = pod_metadata("other-pod");
    member_uid["metadata"]["ownerReferences"] = json!([
        claim_owner("foreign-claim", "foreign-uid"),
        sandbox_owner("other", "member-uid")
    ]);

    for pod in [
        pod_metadata("assigned"),
        tracking,
        claim_label,
        owner_uid,
        owner_name,
        member_uid,
    ] {
        assert!(matches!(
            scan_one(pod, None, false).await,
            Ok(CleanupPodObservation::Pending(
                "native member Pods remain present"
            ))
        ));
    }
    assert_foreign(scan_one(pod_metadata("other-pod"), None, false).await, true);
}

#[tokio::test]
async fn parent_gates_use_exact_provider_observations() {
    for (field, value, ignored) in [
        ("apiVersion", "agents.x-k8s.io", true),
        ("apiVersion", "foreign/agents.x-k8s.io/v1beta1", true),
        ("kind", "Other", true),
        ("name", "assigned", false),
        ("name", "invalid/name", false),
        ("uid", "invalid/uid", false),
    ] {
        let mut owner = sandbox_owner("foreign-member", "foreign-uid");
        owner[field] = json!(value);
        let mut pod = pod_metadata("other-pod");
        pod["metadata"]["ownerReferences"] = json!([owner]);
        assert_foreign(scan_one(pod, None, false).await, ignored);
    }

    let mut pod = pod_metadata("other-pod");
    pod["metadata"]["ownerReferences"] = json!([sandbox_owner("foreign-member", "foreign-uid")]);
    let good = claim_owner("foreign-claim", "foreign-claim-uid");
    let mut noncontroller = good.clone();
    noncontroller["controller"] = json!(false);
    let mut wrong_api = good.clone();
    wrong_api["apiVersion"] = json!("extensions.agents.x-k8s.io/v1");
    let mut wrong_kind = good.clone();
    wrong_kind["kind"] = json!("Other");
    for (owners, expected) in [
        (vec![good.clone()], true),
        (vec![], false),
        (vec![good.clone(), good.clone()], false),
        (vec![noncontroller], false),
        (vec![wrong_api], false),
        (vec![wrong_kind], false),
        (
            vec![claim_owner("invalid/name", "foreign-claim-uid")],
            false,
        ),
        (vec![claim_owner("foreign-claim", "invalid/uid")], false),
        (vec![claim_owner("claim", "foreign-claim-uid")], false),
        (vec![claim_owner("foreign-claim", "claim-uid")], false),
    ] {
        let parent = json!({"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox","metadata":{
            "namespace":"fixture","name":"foreign-member","uid":"foreign-uid","ownerReferences":owners
        }});
        assert_foreign(
            scan_one(pod.clone(), Some(("foreign-member", Some(parent))), false).await,
            expected,
        );
    }
}

#[tokio::test]
async fn orphan_requires_cold_or_exact_warm_pool_evidence() {
    let cold = format!("cma-claim-{}", "a".repeat(48));
    let bad_cold = format!("cma-claim-g{}", "a".repeat(47));
    for (name, label, expected) in [
        (cold.as_str(), Some("foreign-claim-uid"), true),
        (cold.as_str(), None, false),
        (cold.as_str(), Some("invalid/uid"), false),
        (bad_cold.as_str(), Some("foreign-claim-uid"), false),
    ] {
        let mut pod = pod_metadata(name);
        pod["metadata"]["ownerReferences"] = json!([sandbox_owner(name, "foreign-uid")]);
        if let Some(label) = label {
            pod["metadata"]["labels"]["agents.x-k8s.io/claim-uid"] = json!(label);
        }
        assert_foreign(scan_one(pod, Some((name, None)), false).await, expected);
    }

    for (name, config, pool_label, bound, terminating, tracked, expected) in [
        ("pool-sibling", CONFIG, true, true, true, true, true),
        ("pool-sibling", CONFIG, true, false, true, true, false),
        (
            "foreign-pool-sibling",
            FOREIGN_CONFIG,
            true,
            true,
            true,
            true,
            false,
        ),
        ("pool-sibling", CONFIG, true, true, false, true, false),
        ("pool-sibling", CONFIG, true, true, true, false, false),
        (
            "foreign-pool-sibling",
            FOREIGN_CONFIG,
            false,
            false,
            false,
            false,
            true,
        ),
        (
            "foreign-pool-sibling",
            "invalid",
            false,
            false,
            false,
            false,
            false,
        ),
        (
            "other-sibling",
            FOREIGN_CONFIG,
            false,
            false,
            false,
            false,
            false,
        ),
    ] {
        let mut pod = pod_metadata(name);
        pod["metadata"]["ownerReferences"] = json!([sandbox_owner(name, "foreign-uid")]);
        pod["metadata"]["labels"]["cma/pool-config"] = json!(config);
        if pool_label {
            pod["metadata"]["labels"]["agents.x-k8s.io/warm-pool-sandbox"] = json!("pool");
        }
        if terminating {
            pod["metadata"]["deletionTimestamp"] = json!("2026-12-30T00:00:00Z");
        }
        if tracked {
            pod["metadata"]["labels"]["agents.x-k8s.io/sandbox-name-hash"] =
                json!(cma_sandbox_adapter::pods::name_hash(name));
        }
        assert_foreign(scan_one(pod, Some((name, None)), bound).await, expected);
    }
}

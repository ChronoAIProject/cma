use cma_sandbox_adapter::{
    resume_affinity::{PAUSE_NODE, PLACEMENT},
    resume_placement::{
        attachment_name, clear_pause_annotation, observe_pause_pod, pause_pod_node, valid_node,
        AttachmentReader, PauseNode, Placement, RequestIdentity, RUNTIME_REQUEST_ANNOTATION,
    },
    resume_placement_policy::pause_is_fresh,
};
use http::{Request, Response};
use k8s_openapi::api::core::v1::Pod;
use kube::{api::DynamicObject, client::Body, Api, Client, ResourceExt};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    convert::Infallible,
    sync::{Arc, Mutex},
};
use tower::service_fn;

const PVC: &str = "/api/v1/namespaces/fixture/persistentvolumeclaims/home-member";
const PV: &str = "/api/v1/persistentvolumes/retained-pv";
const POD: &str = "/api/v1/namespaces/fixture/pods/member";
const ATTACHMENT_NAME: &str =
    "csi-9a29ffcade88265fa1dd3d52ad1ba1859171a7011ffd04925e59b0bf4a3c57fa";

type Reply = (String, u16, Value);
type Script = Arc<Mutex<VecDeque<Reply>>>;

fn fixture(replies: impl IntoIterator<Item = Reply>) -> (Client, Script) {
    let script = Arc::new(Mutex::new(replies.into_iter().collect::<VecDeque<_>>()));
    let request_script = Arc::clone(&script);
    let service = service_fn(move |request: Request<Body>| {
        let (path, status, value) = request_script
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected Kubernetes read");
        assert_eq!(request.method(), http::Method::GET);
        assert_eq!(request.uri().path(), path);
        async move {
            Ok::<_, Infallible>(
                Response::builder()
                    .status(status)
                    .body(Body::from(value.to_string().into_bytes()))
                    .unwrap(),
            )
        }
    });
    (Client::new(service, "fixture"), script)
}

fn attachment_chain() -> [Reply; 3] {
    [
        (
            PVC.into(),
            200,
            json!({
                "apiVersion":"v1", "kind":"PersistentVolumeClaim",
                "metadata":{"uid":"pvc-uid"}, "status":{"phase":"Bound"},
                "spec":{"volumeName":"retained-pv"}
            }),
        ),
        (
            PV.into(),
            200,
            json!({
                "apiVersion":"v1", "kind":"PersistentVolume",
                "metadata":{"uid":"pv-uid"}, "status":{"phase":"Bound"},
                "spec":{"claimRef":{"uid":"pvc-uid","name":"home-member","namespace":"fixture"},
                        "csi":{"driver":"example.csi","volumeHandle":"volume-handle"}}
            }),
        ),
        (
            format!("/apis/storage.k8s.io/v1/volumeattachments/{ATTACHMENT_NAME}"),
            200,
            json!({
                "apiVersion":"storage.k8s.io/v1", "kind":"VolumeAttachment",
                "metadata":{"uid":"attachment-uid"},
                "spec":{"nodeName":"prior-node","attacher":"example.csi",
                        "source":{"persistentVolumeName":"retained-pv"}},
                "status":{"attached":true}
            }),
        ),
    ]
}

fn prior() -> PauseNode {
    PauseNode::new(
        "member-uid".into(),
        "pvc-uid".into(),
        RequestIdentity::new(1, "request-one".into()),
        "prior-node".into(),
        100,
    )
}

async fn lookup(replies: impl IntoIterator<Item = Reply>) -> Result<Option<String>, kube::Error> {
    let (client, script) = fixture(replies);
    let reader = AttachmentReader::new(client.clone());
    let claims = Api::namespaced(client, "fixture");
    let result = reader
        .attached_uid(&claims, "home-member", "pvc-uid", "fixture", &prior())
        .await;
    assert!(
        script.lock().unwrap().is_empty(),
        "skipped a required Kubernetes read"
    );
    result
}

fn status(code: u16, reason: &str) -> Value {
    json!({"apiVersion":"v1","kind":"Status","status":"Failure","reason":reason,"code":code,"message":"fixture provider response"})
}

#[tokio::test]
async fn native_resume_attachment_qualifies_each_link() {
    assert_eq!(
        attachment_name("volume-handle", "example.csi", "prior-node"),
        ATTACHMENT_NAME
    );
    assert_eq!(
        lookup(attachment_chain()).await.unwrap().as_deref(),
        Some("attachment-uid")
    );

    for (step, pointer, value) in [
        (0, "/metadata/uid", json!("foreign")),
        (
            0,
            "/metadata/deletionTimestamp",
            json!("2025-01-01T00:00:00Z"),
        ),
        (0, "/status/phase", json!("Pending")),
        (0, "/spec/volumeName", Value::Null),
        (
            1,
            "/metadata/deletionTimestamp",
            json!("2025-01-01T00:00:00Z"),
        ),
        (1, "/status/phase", json!("Released")),
        (1, "/spec/claimRef/uid", json!("foreign")),
        (1, "/spec/claimRef/name", json!("wrong-claim")),
        (1, "/spec/claimRef/namespace", json!("foreign")),
        (1, "/spec/csi", Value::Null),
        (
            2,
            "/metadata/deletionTimestamp",
            json!("2025-01-01T00:00:00Z"),
        ),
        (2, "/spec/nodeName", json!("other-node")),
        (2, "/spec/attacher", json!("other.csi")),
        (
            2,
            "/spec/source/persistentVolumeName",
            json!("other-volume"),
        ),
        (2, "/spec/source/persistentVolumeName", Value::Null),
        (2, "/status/attached", json!(false)),
        (
            2,
            "/status/detachError",
            json!({"message":"still detaching"}),
        ),
        (2, "/metadata/uid", Value::Null),
        (2, "/metadata/uid", json!("")),
        (2, "/metadata/uid", json!("bad\u{0085}uid")),
        (2, "/metadata/uid", json!("a".repeat(254))),
    ] {
        let mut chain = attachment_chain()
            .into_iter()
            .take(step + 1)
            .collect::<Vec<_>>();
        let object = &mut chain[step].2;
        let (parent, key) = pointer.rsplit_once('/').unwrap();
        object.pointer_mut(parent).unwrap()[key] = value;
        assert_eq!(lookup(chain).await.unwrap(), None, "{pointer}");
    }

    for (uid, accepted) in [
        (format!("{}a", "é".repeat(126)), true),
        ("é".repeat(127), false),
    ] {
        let mut chain = attachment_chain();
        chain[2].2["metadata"]["uid"] = json!(uid);
        let expected = if accepted { Some(uid) } else { None };
        assert_eq!(lookup(chain).await.unwrap(), expected);
    }

    for step in 0..3 {
        for (code, reason) in [(404, "NotFound"), (403, "Forbidden")] {
            let mut chain = attachment_chain()
                .into_iter()
                .take(step + 1)
                .collect::<Vec<_>>();
            chain[step].1 = code;
            chain[step].2 = status(code, reason);
            let result = lookup(chain).await;
            if code == 404 {
                assert_eq!(result.unwrap(), None);
            } else {
                assert!(
                    matches!(result, Err(kube::Error::Api(error)) if error.code == 403 && error.reason == reason)
                );
            }
        }
    }
}

fn member() -> DynamicObject {
    serde_json::from_value(json!({
        "apiVersion":"agents.x-k8s.io/v1beta1", "kind":"Sandbox",
        "metadata":{"name":"member","uid":"member-uid",
                    "annotations":{"cma/runtime-generation":"2", RUNTIME_REQUEST_ANNOTATION:"request-two"}},
        "spec":{"shutdownTime":"keep-on-object","shutdownPolicy":"keep-on-object","other":true}
    })).unwrap()
}

fn pause_record() -> Value {
    json!({
        "sandbox_uid":"member-uid", "pvc_uid":"pvc-uid",
        "predecessor":{"generation":1,"sha256":"request-one"},
        "node":"prior-node", "observed_at_ms":100
    })
}

fn placement_record() -> Value {
    json!({
        "prior":pause_record(), "successor":{"generation":2,"sha256":"request-two"},
        "attachment_uid":"attachment-uid"
    })
}

fn denied(detail: &str) -> String {
    detail.into()
}

#[test]
fn native_resume_records_preserve_shape_and_authority() {
    let mut patch = json!({});
    let mut desired = member();
    clear_pause_annotation(&desired, &mut patch);
    assert_eq!(patch, json!({}));
    prior().write_annotation(&mut patch).unwrap();
    let annotation = patch["metadata"]["annotations"][PAUSE_NODE]
        .as_str()
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(annotation).unwrap(),
        pause_record()
    );
    desired
        .annotations_mut()
        .insert(PAUSE_NODE.into(), annotation.into());
    clear_pause_annotation(&desired, &mut patch);
    assert!(patch["metadata"]["annotations"][PAUSE_NODE].is_null());

    let value = Placement::new(
        prior(),
        RequestIdentity::new(2, "request-two".into()),
        "attachment-uid".into(),
    );
    value.apply(&mut desired, "fixture/spec", |spec| {
        assert!(spec.get("shutdownTime").is_none() && spec.get("shutdownPolicy").is_none());
        assert_eq!(spec["other"], true);
        let preferred = spec.pointer("/podTemplate/spec/affinity/nodeAffinity/preferredDuringSchedulingIgnoredDuringExecution").unwrap();
        assert_eq!(preferred[0]["preference"]["matchFields"][0]["values"], json!(["prior-node"]));
        Ok("digest".into())
    }, denied).unwrap();
    assert_eq!(desired.data["spec"]["shutdownPolicy"], "keep-on-object");
    assert_eq!(desired.annotations()["fixture/spec"], "digest");
    let retained = &desired.annotations()[PLACEMENT];
    assert_eq!(
        serde_json::from_str::<Value>(retained).unwrap(),
        placement_record()
    );
    let read =
        |member: &DynamicObject| Placement::from_member(member, true, "member-uid", "pvc-uid");
    let placement = read(&desired).unwrap().unwrap();
    assert!(placement.matches_request(&RequestIdentity::new(2, "request-two".into())));
    assert!(!placement.matches_request(&RequestIdentity::new(3, "request-two".into())));
    assert!(placement.matches_predecessor(&RequestIdentity::new(1, "request-one".into())));
    assert!(!placement.matches_predecessor(&RequestIdentity::new(1, "foreign".into())));
    assert_eq!(placement.into_node(), "prior-node");
    assert_eq!(
        Placement::from_member(&desired, false, "member-uid", "pvc-uid").err(),
        Some("native resume placement differs from successor authority")
    );

    for (pointer, replacement) in [
        ("/prior/sandbox_uid", json!("other")),
        ("/prior/pvc_uid", json!("other")),
        ("/prior/node", json!("bad..node")),
        ("/successor/sha256", json!("other")),
        ("/successor/generation", json!(3)),
        ("/prior/predecessor/generation", json!(2)),
        ("/attachment_uid", json!("")),
    ] {
        let mut record = placement_record();
        *record.pointer_mut(pointer).unwrap() = replacement;
        let mut wrong = member();
        wrong
            .annotations_mut()
            .insert(PLACEMENT.into(), record.to_string());
        assert_eq!(
            read(&wrong).err(),
            Some("native resume placement differs from successor authority"),
            "{pointer}"
        );
    }

    let mut wrong_member = desired.clone();
    wrong_member.metadata.uid = Some("foreign".into());
    assert_eq!(
        read(&wrong_member).err(),
        Some("native resume placement differs from successor authority")
    );
    assert!(read(&member()).unwrap().is_none());
    assert!(
        Placement::from_member(&member(), false, "member-uid", "pvc-uid")
            .unwrap()
            .is_none()
    );
    let mut malformed_legacy = member();
    malformed_legacy
        .annotations_mut()
        .insert(PLACEMENT.into(), "invalid JSON".into());
    assert_eq!(
        Placement::from_member(&malformed_legacy, false, "member-uid", "pvc-uid").err(),
        Some("invalid native resume placement record")
    );

    let label = "a".repeat(63);
    let stem = format!("{label}.{label}.{label}.");
    let exact = format!("{stem}{}", "b".repeat(61));
    let above = format!("{stem}{}", "b".repeat(62));
    assert_eq!((exact.len(), above.len()), (253, 254));
    assert!(valid_node(&exact));
    assert!(!valid_node(&above));
    for bad in ["", ".node", "node.", "node..other", "Node", "é"] {
        assert!(!valid_node(bad), "{bad:?}");
    }
    for (annotation, error) in [
        (" ".repeat(2048), "invalid native resume placement record"),
        (" ".repeat(2049), "native resume placement record exceeds its bound"),
        (json!({"extra":true,"prior":pause_record(),"successor":{"generation":2,"sha256":"request-two"},"attachment_uid":"attachment-uid"}).to_string(), "invalid native resume placement record"),
    ] {
        let mut wrong = member();
        wrong.annotations_mut().insert(PLACEMENT.into(), annotation);
        assert_eq!(read(&wrong).err(), Some(error));
    }

    assert!(pause_is_fresh(Some(60_100), 100));
    assert!(!pause_is_fresh(Some(60_101), 100));
    assert!(!pause_is_fresh(Some(99), 100));
    assert!(!pause_is_fresh(None, 100));

    let mut pod: Pod = serde_json::from_value(pod_value()).unwrap();
    assert_eq!(
        pause_pod_node(&pod, true, "home-member"),
        Some("prior-node")
    );
    assert_eq!(pause_pod_node(&pod, false, "home-member"), None);
    assert_eq!(pause_pod_node(&pod, true, "other-claim"), None);
    pod.metadata.uid = None;
    assert_eq!(pause_pod_node(&pod, true, "home-member"), None);
}

fn pod_value() -> Value {
    json!({
        "apiVersion":"v1", "kind":"Pod", "metadata":{"uid":"pod-uid"},
        "spec":{"containers":[],"nodeName":"prior-node",
                "volumes":[{"name":"home","persistentVolumeClaim":{"claimName":"home-member"}}]}
    })
}

#[tokio::test(start_paused = true)]
async fn pause_pod_observation_ends_at_the_existing_deadline() {
    for (code, value, found) in [
        (200, pod_value(), true),
        (404, status(404, "NotFound"), false),
        (403, status(403, "Forbidden"), false),
    ] {
        let (client, script) = fixture([(POD.into(), code, value)]);
        assert_eq!(
            observe_pause_pod(&Api::namespaced(client, "fixture"), "member")
                .await
                .is_some(),
            found
        );
        assert!(script.lock().unwrap().is_empty());
    }
    let service = service_fn(|_: Request<Body>| async {
        std::future::pending::<Result<Response<Body>, Infallible>>().await
    });
    let pods = Api::namespaced(Client::new(service, "fixture"), "fixture");
    let started = tokio::time::Instant::now();
    assert!(observe_pause_pod(&pods, "member").await.is_none());
    assert_eq!(started.elapsed(), std::time::Duration::from_millis(500));
}

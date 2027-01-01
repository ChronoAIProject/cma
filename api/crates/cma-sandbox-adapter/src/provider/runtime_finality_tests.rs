use std::collections::BTreeMap;
use std::time::Duration;

use super::super::super::reclaimer_api::{BatchSandboxReclaimer, DISPATCH_LABEL, dispatch_marker};
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_contract::{
    error::AdapterError,
    provider_finality::{RuntimeProviderIncarnation, RuntimeProvisionReceipt},
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio::io::AsyncWriteExt;

const HANDLE: &str = "runtime-finality";
const OPERATION: &str = "original-dispatch-1";

struct Fixture {
    reclaimer: BatchSandboxReclaimer,
    requests: Arc<Mutex<Vec<String>>>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Fixture {
    async fn finish(mut self) -> Vec<String> {
        tokio::time::timeout(Duration::from_secs(2), &mut self.task)
            .await
            .expect("every expected provider request was sent")
            .expect("fixture completed");
        let requests = self.requests.lock().unwrap().clone();
        assert!(requests.iter().all(|request| !request.contains("watch=")));
        requests
    }
    async fn original(&self) -> RuntimeProvisionReceipt {
        let observation = self
            .reclaimer
            .observe_before_dispatch(OPERATION)
            .await
            .unwrap();
        self.reclaimer
            .capture_for_binding(
                &RuntimeHandle::new(HANDLE),
                OPERATION,
                &"a".repeat(64),
                &"b".repeat(64),
                &request_metadata(),
                observation,
            )
            .await
            .unwrap()
    }
}

async fn serve(replies: Vec<(u16, String)>) -> Fixture {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let observed = requests.clone();
    let task = tokio::spawn(async move {
        for (status, body) in replies {
            let (mut stream, _) = listener.accept().await.unwrap();
            let request = crate::provider_test_support::read_request(&mut stream).await;
            observed.lock().unwrap().push(request);
            let response = format!(
                "HTTP/1.1 {status} Fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).await.unwrap();
            stream.shutdown().await.unwrap();
        }
    });
    let config = kube::Config::new(format!("http://{address}").parse().unwrap());
    Fixture {
        reclaimer: BatchSandboxReclaimer::namespaced(
            kube::Client::try_from(config).unwrap(),
            "cma-test",
        )
        .for_creator("cma-test")
        .with_finality_authority("https://original-cluster")
        .unwrap(),
        requests,
        task,
    }
}

fn object(uid: &str, version: &str) -> Value {
    json!({
        "apiVersion":"sandbox.opensandbox.io/v1alpha1", "kind":"BatchSandbox",
        "metadata":{
            "name":HANDLE, "namespace":"cma-test", "uid":uid,
            "resourceVersion":version, "generation":1,
            "labels":{
                "opensandbox.io/id":HANDLE, "cma/control-plane":"cma-test",
                "cma/sandbox":"sandbox-original", "cma/runtime-generation":"1",
                "cma/spec-sha256":"original-spec",
                DISPATCH_LABEL:dispatch_marker(OPERATION).unwrap()
            }
        },
        "spec":{"replicas":1}, "status":{"phase":"Running"}
    })
}
fn row(value: Value) -> (u16, String) {
    (200, value.to_string())
}
fn list(kind: &str, version: &str, rows: Vec<Value>, cursor: &str) -> (u16, String) {
    row(json!({
        "apiVersion":"v1", "kind":kind,
        "metadata":{"resourceVersion":version,"continue":cursor}, "items":rows
    }))
}
fn baseline() -> (u16, String) {
    list("BatchSandboxList", "10", vec![], "")
}
fn pinned() -> (u16, String) {
    row(object("original-uid", "11"))
}
fn request_metadata() -> BTreeMap<String, String> {
    BTreeMap::from([
        ("cma/control-plane".into(), "cma-test".into()),
        ("cma/sandbox".into(), "sandbox-original".into()),
        ("cma/runtime-generation".into(), "1".into()),
        ("cma/spec-sha256".into(), "original-spec".into()),
        (DISPATCH_LABEL.into(), dispatch_marker(OPERATION).unwrap()),
    ])
}
fn success() -> (u16, String) {
    row(json!({"apiVersion":"v1","kind":"Status","status":"Success","code":200}))
}

#[tokio::test]
async fn binding_get_pins_uid_and_rejects_later_replacement_with_copied_labels_without_watch() {
    let fixture = serve(vec![
        baseline(),
        pinned(),
        row(object("original-uid", "12")),
        row(object("replacement-uid", "13")),
    ])
    .await;
    let original = fixture.original().await;
    assert_eq!(original.incarnation().uid(), "original-uid");
    assert_eq!(original.incarnation().binding_resource_version(), "11");
    assert_eq!(original.pre_dispatch_list_version(), "10");
    assert_eq!(original.provider_response_sha256(), "b".repeat(64));
    fixture
        .reclaimer
        .require_bound_runtime(&original)
        .await
        .unwrap();
    assert!(
        fixture
            .reclaimer
            .require_bound_runtime(&original)
            .await
            .is_err()
    );
    let requests = fixture.finish().await;
    assert!(requests[0].contains("labelSelector=cma%2Fprovider-dispatch%3D"));
    let query = requests[1].lines().next().unwrap();
    assert_eq!(
        query,
        "GET /apis/sandbox.opensandbox.io/v1alpha1/namespaces/cma-test/batchsandboxes/runtime-finality HTTP/1.1"
    );
}

#[tokio::test]
async fn binding_get_requires_present_readable_object_and_exact_request_metadata() {
    let mut changed_metadata = object("candidate-uid", "11");
    changed_metadata["metadata"]["labels"]["cma/sandbox"] = json!("another-sandbox");
    let mut missing_metadata = object("candidate-uid", "11");
    missing_metadata["metadata"]["labels"]
        .as_object_mut()
        .unwrap()
        .remove("cma/spec-sha256");
    let mut copied_dispatch = object("candidate-uid", "11");
    copied_dispatch["metadata"]["labels"][DISPATCH_LABEL] = json!("another-dispatch");
    let missing = json!({"apiVersion":"v1","kind":"Status","status":"Failure","reason":"NotFound","message":"missing","code":404});
    let forbidden = json!({"apiVersion":"v1","kind":"Status","status":"Failure","reason":"Forbidden","message":"forbidden","code":403});
    for response in [
        (404, missing.to_string()),
        (403, forbidden.to_string()),
        (200, String::new()),
        row(changed_metadata),
        row(missing_metadata),
        row(copied_dispatch),
    ] {
        let fixture = serve(vec![baseline(), response]).await;
        let observation = fixture
            .reclaimer
            .observe_before_dispatch(OPERATION)
            .await
            .unwrap();
        assert!(
            fixture
                .reclaimer
                .capture_for_binding(
                    &RuntimeHandle::new(HANDLE),
                    OPERATION,
                    &"a".repeat(64),
                    &"b".repeat(64),
                    &request_metadata(),
                    observation,
                )
                .await
                .is_err()
        );
        assert_eq!(fixture.finish().await.len(), 2);
    }
}

#[tokio::test]
async fn binding_get_compares_encoded_hash_labels_to_canonical_request_metadata() {
    let canonical = format!("-{}", "a".repeat(42));
    let mut candidate = object("original-uid", "11");
    candidate["metadata"]["labels"]["cma/spec-sha256"] = json!(format!("h.{canonical}"));
    let fixture = serve(vec![baseline(), row(candidate)]).await;
    let observation = fixture
        .reclaimer
        .observe_before_dispatch(OPERATION)
        .await
        .unwrap();
    let mut metadata = request_metadata();
    metadata.insert("cma/spec-sha256".into(), canonical);
    let receipt = fixture
        .reclaimer
        .capture_for_binding(
            &RuntimeHandle::new(HANDLE),
            OPERATION,
            &"a".repeat(64),
            &"b".repeat(64),
            &metadata,
            observation,
        )
        .await
        .unwrap();
    assert_eq!(receipt.incarnation().uid(), "original-uid");
    fixture.finish().await;
}

#[tokio::test]
async fn pre_dispatch_list_rejects_existing_marker_or_incomplete_baseline() {
    for initial in [
        list("BatchSandboxList", "10", vec![object("old-uid", "9")], ""),
        list("BatchSandboxList", "10", vec![], "more"),
    ] {
        let fixture = serve(vec![initial]).await;
        assert!(
            fixture
                .reclaimer
                .observe_before_dispatch(OPERATION)
                .await
                .is_err()
        );
        assert_eq!(fixture.finish().await.len(), 1);
    }
}

#[tokio::test]
async fn finality_requires_acknowledged_uid_delete_and_complete_absence() {
    let fixture = serve(vec![
        baseline(),
        pinned(),
        row(object("original-uid", "15")),
        success(),
        list("BatchSandboxList", "20", vec![], ""),
        list("PodList", "21", vec![], "next-page"),
        list("PodList", "21", vec![], ""),
    ])
    .await;
    let original = fixture.original().await;
    let proof = fixture
        .reclaimer
        .finalize_bound_runtime(&original, "delete-1")
        .await
        .unwrap();
    assert_eq!(proof.original(), &original);
    assert_eq!(proof.delete_resource_version(), "15");
    assert_eq!(proof.absent_runtime_list_version(), "20");
    assert_eq!(proof.absent_owned_pods_list_version(), "21");
    let requests = fixture.finish().await;
    let delete: Value =
        serde_json::from_str(requests[3].split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(
        delete["preconditions"],
        json!({"uid":"original-uid","resourceVersion":"15"})
    );
    assert_eq!(delete["propagationPolicy"], "Foreground");
    assert!(requests[6].contains("continue=next-page"));
}

#[tokio::test]
async fn missing_delete_response_cannot_be_replaced_by_absence() {
    let missing = json!({"apiVersion":"v1","kind":"Status","status":"Failure","reason":"NotFound","message":"missing","code":404});
    let fixture = serve(vec![
        baseline(),
        pinned(),
        row(object("original-uid", "15")),
        (404, missing.to_string()),
    ])
    .await;
    let original = fixture.original().await;
    assert!(
        fixture
            .reclaimer
            .finalize_bound_runtime(&original, "delete-1")
            .await
            .is_err()
    );
    assert_eq!(fixture.finish().await.len(), 4);
}

#[tokio::test]
async fn incomplete_or_inconsistent_owned_pod_inventory_cannot_authorize_finality() {
    for second_page in [
        list("PodList", "21", vec![], "next-page"),
        list("PodList", "22", vec![], ""),
    ] {
        let fixture = serve(vec![
            baseline(),
            pinned(),
            row(object("original-uid", "15")),
            success(),
            list("BatchSandboxList", "20", vec![], ""),
            list("PodList", "21", vec![], "next-page"),
            second_page,
        ])
        .await;
        let original = fixture.original().await;
        assert!(
            fixture
                .reclaimer
                .finalize_bound_runtime(&original, "delete-1")
                .await
                .is_err()
        );
        assert_eq!(fixture.finish().await.len(), 7);
    }
}
#[tokio::test]
async fn allocation_absence_refuses_incomplete_original_and_rebound_name_observations() {
    let mut without_uid = object("original-uid", "20");
    without_uid["metadata"]
        .as_object_mut()
        .unwrap()
        .remove("uid");
    for (rows, cursor, rejected, reason) in [
        (
            vec![object("original-uid", "20"), object("replacement", "20")],
            "",
            true,
            "allocation absence listing is incomplete",
        ),
        (
            vec![object("original-uid", "20")],
            "next-page",
            true,
            "allocation absence listing is incomplete",
        ),
        (
            vec![object("original-uid", "20")],
            "",
            false,
            "original allocation is still present",
        ),
        (
            vec![object("replacement", "20")],
            "",
            true,
            "original allocation name was replaced",
        ),
        (
            vec![without_uid],
            "",
            true,
            "original allocation name was replaced",
        ),
    ] {
        let fixture = serve(vec![
            baseline(),
            pinned(),
            list("BatchSandboxList", "20", rows, cursor),
        ])
        .await;
        let original = fixture.original().await;
        match fixture
            .reclaimer
            .observe_allocation_absence(&original)
            .await
        {
            Err(AdapterError::Rejected(detail)) if rejected => assert_eq!(detail, reason),
            Err(AdapterError::Unavailable(detail)) if !rejected => assert_eq!(detail, reason),
            _ => panic!("expected the original refusal for {reason}"),
        }
        let requests = fixture.finish().await;
        assert_eq!(requests.len(), 3);
        assert!(requests.iter().all(|request| request.starts_with("GET ")));
    }
}

#[tokio::test]
async fn allocation_absence_requires_complete_pod_census_within_the_original_bound() {
    for last_page_count in [1, 2] {
        let first_page = (0..9_999)
            .map(|index| json!({"metadata":{"name":format!("unowned-{index}")}}))
            .collect();
        let last_page = (0..last_page_count)
            .map(|index| json!({"metadata":{"name":format!("last-{index}")}}))
            .collect();
        let mut responses = vec![
            baseline(),
            pinned(),
            list("BatchSandboxList", "20", vec![], ""),
            list("PodList", "21", first_page, "next-page"),
            list("PodList", "21", last_page, ""),
        ];
        if last_page_count == 1 {
            responses.push(list("BatchSandboxList", "22", vec![], ""));
        }
        let fixture = serve(responses).await;
        let original = fixture.original().await;
        let result = fixture
            .reclaimer
            .observe_allocation_absence(&original)
            .await;
        if last_page_count == 1 {
            assert_eq!(result.unwrap().observation_versions(), ("22", "21"));
        } else {
            assert!(matches!(
                result,
                Err(AdapterError::Unavailable(detail))
                    if detail == "pod inventory exceeded finality bound"
            ));
        }
        let requests = fixture.finish().await;
        assert_eq!(requests.len(), 5 + usize::from(last_page_count == 1));
        assert!(requests[4].contains("continue=next-page"));
        assert!(requests.iter().all(|request| request.starts_with("GET ")));
    }
}

#[tokio::test]
async fn receipted_delete_polls_original_uid_and_accepts_a_rebound_name_with_version() {
    let fixture = serve(vec![
        baseline(),
        pinned(),
        row(object("original-uid", "15")),
        success(),
        list(
            "BatchSandboxList",
            "",
            vec![object("original-uid", "15")],
            "",
        ),
        list(
            "BatchSandboxList",
            "20",
            vec![object("replacement-uid", "19")],
            "",
        ),
        list("PodList", "21", vec![], ""),
    ])
    .await;
    let original = fixture.original().await;
    let receipt = fixture
        .reclaimer
        .finalize_bound_runtime(&original, "delete-1")
        .await
        .unwrap();
    assert_eq!(receipt.original(), &original);
    assert_eq!(receipt.absent_runtime_list_version(), "20");
    assert_eq!(receipt.absent_owned_pods_list_version(), "21");
    let requests = fixture.finish().await;
    assert_eq!(requests.len(), 7);
    assert!(requests[3].starts_with("DELETE "));
    assert!(requests[4].contains("batchsandboxes?"));
    assert!(requests[5].contains("batchsandboxes?"));
    assert!(requests[6].contains("/pods?"));
}

#[tokio::test]
async fn allocation_absence_refuses_original_owner_after_unrelated_pods_and_references() {
    let original_owner = json!({
        "apiVersion": "sandbox.opensandbox.io/v1alpha1",
        "kind": "BatchSandbox",
        "name": HANDLE,
        "uid": "original-uid",
    });
    let foreign_owner = json!({
        "apiVersion": "sandbox.opensandbox.io/v1alpha1",
        "kind": "BatchSandbox",
        "name": "other",
        "uid": "foreign-uid",
    });
    let fixture = serve(vec![
        baseline(),
        pinned(),
        list("BatchSandboxList", "20", vec![], ""),
        list(
            "PodList",
            "21",
            vec![
                json!({"metadata": {"name": "first", "ownerReferences": [foreign_owner.clone()]}}),
                json!({"metadata": {"name": "second", "ownerReferences": [foreign_owner, original_owner]}}),
            ],
            "must-not-be-read",
        ),
    ])
    .await;
    let original = fixture.original().await;
    assert!(matches!(
        fixture.reclaimer.observe_allocation_absence(&original).await,
        Err(AdapterError::Unavailable(detail)) if detail == "original allocation still owns Pods"
    ));
    let requests = fixture.finish().await;
    assert_eq!(requests.len(), 4);
    assert!(requests.iter().all(|request| request.starts_with("GET ")));
}

#[tokio::test]
async fn allocation_absence_rejects_changed_scope_before_any_absence_read() {
    let fixture = serve(vec![baseline(), pinned()]).await;
    let original = fixture.original().await;
    let other = fixture
        .reclaimer
        .clone()
        .with_finality_authority("https://different-cluster")
        .unwrap();
    assert!(matches!(
        other.observe_allocation_absence(&original).await,
        Err(AdapterError::Rejected(detail))
            if detail == "allocation absence belongs to another provider scope"
    ));
    let incarnation = original.incarnation();
    let foreign_namespace = RuntimeProvisionReceipt::new(
        original.operation_id().into(),
        original.request_sha256().into(),
        original.provider_response_sha256().into(),
        original.handle().clone(),
        RuntimeProviderIncarnation::new(
            incarnation.scope().clone(),
            "different".into(),
            incarnation.name().into(),
            incarnation.uid().into(),
            incarnation.generation(),
            incarnation.binding_resource_version().into(),
            incarnation.identity_sha256().into(),
        ),
        original.pre_dispatch_list_version().into(),
    );
    assert!(matches!(
        fixture.reclaimer.observe_allocation_absence(&foreign_namespace).await,
        Err(AdapterError::Rejected(detail))
            if detail == "allocation absence belongs to another provider scope"
    ));
    assert_eq!(fixture.finish().await.len(), 2);
}

#[tokio::test]
async fn allocation_absence_refuses_zero_version_before_the_next_read() {
    for (allocation_version, pod_version, reason) in [
        ("0", None, "allocation observation has no version"),
        ("20", Some("0"), "Pod observation has no version"),
    ] {
        let mut replies = vec![
            baseline(),
            pinned(),
            list("BatchSandboxList", allocation_version, vec![], ""),
        ];
        if let Some(version) = pod_version {
            replies.push(list("PodList", version, vec![], ""));
        }
        let fixture = serve(replies).await;
        let original = fixture.original().await;
        assert!(matches!(
            fixture.reclaimer.observe_allocation_absence(&original).await,
            Err(AdapterError::Unavailable(detail)) if detail == reason
        ));
        assert_eq!(
            fixture.finish().await.len(),
            3 + usize::from(pod_version.is_some())
        );
    }
}

#[tokio::test]
async fn allocation_absence_refuses_a_nonconsecutive_repeated_cursor() {
    let fixture = serve(vec![
        baseline(),
        pinned(),
        list("BatchSandboxList", "20", vec![], ""),
        list("PodList", "21", vec![], "first"),
        list("PodList", "21", vec![], "second"),
        list("PodList", "21", vec![], "first"),
    ])
    .await;
    let original = fixture.original().await;
    assert!(matches!(
        fixture.reclaimer.observe_allocation_absence(&original).await,
        Err(AdapterError::Unavailable(detail)) if detail == "pod inventory did not advance"
    ));
    let requests = fixture.finish().await;
    assert_eq!(requests.len(), 6);
    assert!(requests[4].contains("continue=first"));
    assert!(requests[5].contains("continue=second"));
}

#[tokio::test]
async fn dispatch_refuses_missing_or_mismatched_later_metadata() {
    for value in [None, Some("wrong"), Some("exact")] {
        let mut live = object("original-uid", "11");
        if let Some(value) = value {
            live["metadata"]["labels"]["z-later"] = json!(value);
        }
        live["metadata"]["labels"]["z-extra"] = json!("observed-only");
        let fixture = serve(vec![baseline(), row(live)]).await;
        let observation = fixture
            .reclaimer
            .observe_before_dispatch(OPERATION)
            .await
            .unwrap();
        let mut expected = request_metadata();
        expected.insert("z-later".into(), "exact".into());
        let result = fixture
            .reclaimer
            .capture_for_binding(
                &RuntimeHandle::new(HANDLE),
                OPERATION,
                &"a".repeat(64),
                &"b".repeat(64),
                &expected,
                observation,
            )
            .await;
        if value == Some("exact") {
            assert_eq!(result.unwrap().incarnation().uid(), "original-uid");
        } else {
            assert!(matches!(
                result,
                Err(AdapterError::Rejected(detail))
                    if detail == "runtime metadata does not match the dispatched request"
            ));
        }
        assert_eq!(fixture.finish().await.len(), 2);
    }
}

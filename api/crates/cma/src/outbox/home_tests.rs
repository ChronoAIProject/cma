use std::sync::Mutex;

use axum::{
    body::Body,
    extract::State,
    http::{Method, Request, StatusCode},
    response::{IntoResponse, Response},
    Json, Router,
};
use layer3_adapter::{
    agent_sandbox::{
        AgentSandboxClient, AgentSandboxConfig, NativeHomeVolumes, NativePoolBinding,
        NativePoolClaim, NativePoolClaimRequest, NativePoolHomeOrigin, NativePoolSpec,
    },
    runtime_bootstrap::RUNTIME_BOOTSTRAP_LABEL,
    HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest, RuntimeImage,
    RUNTIME_CONTRACT_LABEL, RUNTIME_CONTRACT_VERSION,
};
use serde_json::{json, Value};

use super::*;

/// Drive the real executor for an exact claimed Mongo row with the caller's
/// provider transport and allocator authority. The caller commits the result.
pub(crate) async fn settle_claimed_home(
    release: &HomeRelease,
    debt: &DebtCandidate,
    claim: &ClaimToken,
    current: &(dyn Fn() -> bool + Send + Sync),
) -> Result<AttemptResult, HomeReleaseFailure> {
    release.settle(debt, claim, current).await
}

const NAMESPACE: &str = "fixture";
const ALLOCATION: &str = "original-member";

#[derive(Clone, Copy, Debug)]
enum Hold {
    None,
    Claim,
    Member,
    OwnedPod,
    ReplacementPvc,
    Timeout,
    PartialList,
}

#[derive(Default)]
struct Record {
    calls: Mutex<Vec<(Method, String)>>,
    volume: Mutex<Option<Value>>,
    pod: Mutex<Option<Value>>,
    watch_sizes: Mutex<Vec<usize>>,
}

struct Fixture {
    client: AgentSandboxClient,
    storage: NativeHomeVolumes,
    record: Arc<Record>,
    original: NativePoolCleanup,
    attachment: HomeVolumeAttachment,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Fixture {
    async fn new(hold: Hold) -> Self {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let address = listener.local_addr().unwrap();
        let record = Arc::new(Record::default());
        if matches!(hold, Hold::OwnedPod) {
            *record.pod.lock().unwrap() = Some(json!({
                "apiVersion":"v1", "kind":"Pod",
                "metadata":{"name":"unlabeled-owned-pod","namespace":NAMESPACE,"uid":"original-pod",
                    "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
                        "name":ALLOCATION,"uid":"original-sandbox","controller":true}]}
            }));
        }
        let router = Router::new()
            .fallback(response)
            .with_state((record.clone(), hold));
        let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let wire = kube::Client::try_from(kube::Config::new(
            format!("http://{address}").parse().unwrap(),
        ))
        .unwrap();
        let config = AgentSandboxConfig {
            namespace: NAMESPACE.into(),
            deployment: "fixture-controller".into(),
            runtime_class: None,
            service_account: "fixture-service".into(),
            image_pull_secrets: Vec::new(),
            template_network_policy: None,
            template_fs_group_change_policy: None,
            native_claim_guard_enabled: false,
            native_resume_placement_enabled: false,
            runtime_startup_breaker_enabled: false,
            control_key: "fixture".repeat(8),
        };
        let client = AgentSandboxClient::new(wire.clone(), config.clone(), "fixture")
            .unwrap()
            .with_zero_list_mode(true);
        let storage = NativeHomeVolumes::new(wire, config.clone(), "fixture").unwrap();
        let home = HomeVolumeRequest {
            volume_id: "fixture-volume".into(),
            sandbox_id: "fixture-sandbox".into(),
            scope: storage.allocation_scope(),
            policy: HomeVolumePolicy {
                mode: HomeVolumeMode::NativeVctEmptyV1,
                storage_class: "fixture-class".into(),
                capacity_gib: 64,
                template_name: String::new(),
                template_generation: String::new(),
            },
        };
        let plan = client
            .warm_pools()
            .plan(&NativePoolSpec {
                cold_canary: false,
                generation: 0,
                image: RuntimeImage {
                    uri: format!("fixture.invalid/runtime@sha256:{}", "a".repeat(64)),
                    labels: [
                        (RUNTIME_BOOTSTRAP_LABEL.into(), "1".into()),
                        (
                            RUNTIME_CONTRACT_LABEL.into(),
                            RUNTIME_CONTRACT_VERSION.to_string(),
                        ),
                    ]
                    .into(),
                },
                cpu_millis: 1000,
                memory_mib: 1024,
                home: home.policy.clone(),
            })
            .unwrap();
        let request = NativePoolClaimRequest {
            home: home.clone(),
            pool: NativePoolBinding {
                name: format!("cma-pool-{}", &plan.config_sha256[..48]),
                uid: "original-pool".into(),
                template_name: format!("cma-template-{}", &plan.config_sha256[..48]),
                template_uid: "original-template".into(),
                spec: plan.spec,
                pod_policy: plan.pod_policy,
                config_sha256: plan.config_sha256,
            },
            runtime_generation: 1,
        };
        let suffix = digest(&(
            &config.deployment,
            &home.sandbox_id,
            request.runtime_generation,
        ))
        .unwrap();
        let claim = NativePoolClaim {
            request: request.clone(),
            name: format!("cma-claim-{}", &suffix[..48]),
            uid: "original-claim".into(),
            resource_version: "1".into(),
            sandbox_name: Some(ALLOCATION.into()),
        };
        let receipt = HomeVolumeReceipt {
            volume_id: home.volume_id.clone(),
            request_sha256: home.computed_sha256(),
            storage_reference: format!("home-{ALLOCATION}"),
            storage_generation: "original-pvc".into(),
            native_authority: Some(Box::new(NativePoolHomeOrigin {
                claim: claim.clone(),
                sandbox_uid: "original-sandbox".into(),
                pvc_uid: "original-pvc".into(),
            })),
        };
        let (original, attachment) = confirmed(
            &home.sandbox_id,
            &HomeTarget {
                allocation_id: ALLOCATION.into(),
                allocation_uid: "original-sandbox".into(),
                home: home.clone(),
                receipt: Some(receipt),
            },
        )
        .unwrap();
        Self {
            client,
            storage,
            record,
            original,
            attachment,
            task,
        }
    }

    fn set_original_volume(&self) {
        let receipt = &self.attachment.receipt;
        let policy = &self.attachment.request.policy;
        let origin = receipt.native_authority.as_ref().unwrap();
        *self.record.volume.lock().unwrap() = Some(json!({
            "apiVersion": "v1", "kind": "PersistentVolumeClaim",
            "metadata": {
                "name": receipt.storage_reference, "namespace": NAMESPACE,
                "uid": receipt.storage_generation, "resourceVersion": "9",
                "labels": {"cma/pool-config": &origin.claim.request.pool.config_sha256[..52]},
                "annotations": {"cma/home-layout": "native-vct-empty-v1"},
                "ownerReferences": [{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
                    "name":ALLOCATION,"uid":origin.sandbox_uid,"controller":true}]
            },
            "spec": {
                "storageClassName": policy.storage_class,
                "accessModes": ["ReadWriteOncePod"],
                "resources": {"requests": {"storage": format!("{}Gi", policy.capacity_gib)}}
            }
        }));
    }

    async fn verify(&self) -> Result<(), HomeReleaseFailure> {
        // The fixture begins with an exact provider plan and a previously fenced allocator.
        tokio::time::timeout(
            std::time::Duration::from_secs(2),
            clean_and_confirm(
                self.client.warm_pools(),
                &self.storage,
                &self.original,
                Some(&self.attachment),
                &|| true,
            ),
        )
        .await
        .unwrap_or(Err(HomeReleaseFailure::Retry(AttemptError::Unavailable)))
    }

    fn calls(&self) -> Vec<(Method, String)> {
        self.record.calls.lock().unwrap().clone()
    }
}

async fn response(
    State((record, hold)): State<(Arc<Record>, Hold)>,
    req: Request<Body>,
) -> Response {
    if req.uri().path().ends_with("/pods")
        && req.uri().query().is_some_and(|q| q.contains("watch=true"))
    {
        record
            .calls
            .lock()
            .unwrap()
            .push((req.method().clone(), req.uri().path().into()));
        assert!(req
            .uri()
            .query()
            .unwrap()
            .contains("sendInitialEvents=true"));
        if matches!(hold, Hold::Timeout) {
            return std::future::pending().await;
        }
        let mut body = String::new();
        if let Some(pod) = record.pod.lock().unwrap().as_ref() {
            body.push_str(&format!("{}\n", json!({"type":"ADDED","object":pod})));
        }
        if !matches!(hold, Hold::PartialList) {
            body.push_str(&format!("{}\n", json!({"type":"BOOKMARK","object":{"apiVersion":"v1","kind":"Pod",
                    "metadata":{"resourceVersion":"10","annotations":{"k8s.io/initial-events-end":"true"}}}})));
        }
        record.watch_sizes.lock().unwrap().push(body.len());
        return body.into_response();
    }
    ordinary_response(&record, hold, req).into_response()
}

fn ordinary_response(record: &Record, hold: Hold, req: Request<Body>) -> (StatusCode, Json<Value>) {
    let path = req.uri().path();
    record
        .calls
        .lock()
        .unwrap()
        .push((req.method().clone(), path.into()));
    let resource = path.rsplit('/').next().unwrap();
    if resource.starts_with("cma-claim-") && matches!(hold, Hold::Claim) {
        return status(StatusCode::CONFLICT, "Conflict");
    }
    if resource == ALLOCATION && path.contains("/sandboxes/") && matches!(hold, Hold::Member) {
        return status(StatusCode::CONFLICT, "Conflict");
    }
    if resource == format!("home-{ALLOCATION}") {
        if let Some(volume) = record.volume.lock().unwrap().clone() {
            return (StatusCode::OK, Json(volume));
        }
    }
    if resource == format!("home-{ALLOCATION}") && matches!(hold, Hold::ReplacementPvc) {
        return (
            StatusCode::OK,
            Json(json!({
                "apiVersion": "v1", "kind": "PersistentVolumeClaim",
                "metadata": {"name":resource,"namespace":NAMESPACE,"uid":"replacement-pvc","resourceVersion":"9"},
            })),
        );
    }
    let pod = record.pod.lock().unwrap().clone();
    if path.contains("/pods/") {
        if let Some(pod) = pod.filter(|row| row["metadata"]["name"] == resource) {
            return (StatusCode::OK, Json(pod));
        }
        return status(StatusCode::NOT_FOUND, "NotFound");
    }
    let (api, kind) = match resource {
        "pods" => ("v1", "PodList"),
        "sandboxes" => ("agents.x-k8s.io/v1beta1", "SandboxList"),
        "persistentvolumeclaims" => ("v1", "PersistentVolumeClaimList"),
        _ => return status(StatusCode::NOT_FOUND, "NotFound"),
    };
    let pod_version = if pod.is_some() { "9" } else { "10" };
    let pods = if resource == "pods" {
        pod.as_slice()
    } else {
        &[]
    };
    let continuation = if resource == "pods" && matches!(hold, Hold::PartialList) {
        "incomplete"
    } else {
        ""
    };
    (
        StatusCode::OK,
        Json(json!({
            "apiVersion":api,"kind":kind,
            "metadata":{"resourceVersion":pod_version,"continue":continuation},
            "items":pods
        })),
    )
}

fn status(code: StatusCode, reason: &str) -> (StatusCode, Json<Value>) {
    (
        code,
        Json(json!({"apiVersion":"v1","kind":"Status","status":"Failure",
        "reason":reason,"message":reason,"code":code.as_u16()})),
    )
}

#[tokio::test]
async fn d4_outbox_no_home_release_before_claim_crd_and_every_owned_pod_are_gone() {
    for hold in [Hold::Claim, Hold::Member, Hold::OwnedPod] {
        let fixture = Fixture::new(hold).await;
        let held = fixture.verify().await;
        assert!(fixture
            .calls()
            .iter()
            .all(|(_, path)| !path.ends_with("/persistentvolumeclaims")));
        if matches!(hold, Hold::OwnedPod) {
            let first = fixture.record.watch_sizes.lock().unwrap().clone();
            assert_eq!(first.len(), 1);
            fixture.record.pod.lock().unwrap().take().unwrap();
            fixture
                .verify()
                .await
                .expect("the same Home must clear after its last Pod is gone");
            let sizes = fixture.record.watch_sizes.lock().unwrap().clone();
            eprintln!("Pod metadata response body bytes, held then cleared: {sizes:?}");
            assert_eq!(sizes.len(), 3, "one fresh stream for each release boundary");
            assert!(sizes[0] > sizes[1] && sizes[1] == sizes[2]);
        }
        assert!(held.is_err(), "{hold:?}");
    }
}

#[tokio::test]
async fn d4_outbox_pvc_404_requires_fresh_exact_absence_proof() {
    let fixture = Fixture::new(Hold::None).await;
    fixture.set_original_volume();
    assert_eq!(fixture.attachment.request.policy.capacity_gib, 64);
    assert_eq!(
        fixture.verify().await,
        Err(HomeReleaseFailure::Retry(AttemptError::Unavailable))
    );
    assert!(fixture
        .calls()
        .iter()
        .all(|(method, _)| *method == Method::GET));
    *fixture.record.volume.lock().unwrap() = None;
    fixture.record.calls.lock().unwrap().clear();
    fixture.verify().await.unwrap();
    let calls = fixture.calls();
    let pvc_path = format!("/persistentvolumeclaims/home-{ALLOCATION}");
    let member_path = format!("/sandboxes/{ALLOCATION}");
    let volume = calls
        .iter()
        .rposition(|(_, path)| path.ends_with(&pvc_path))
        .unwrap();
    assert!(calls[..volume]
        .iter()
        .any(|(_, path)| path.ends_with("/pods")));
    assert!(calls[..volume]
        .iter()
        .any(|(_, path)| path.ends_with(&member_path)));
    assert!(calls[..volume]
        .iter()
        .any(|(_, path)| path.contains("/sandboxclaims/cma-claim-")));
    assert!(calls
        .iter()
        .all(|(method, path)| *method == Method::GET && !path.contains("9090")));
    fixture.verify().await.unwrap();
    assert!(fixture.calls().len() > calls.len());
}

#[tokio::test]
async fn d4_outbox_mismatched_uid_timeout_and_partial_list_preserve_home() {
    for hold in [Hold::ReplacementPvc, Hold::Timeout, Hold::PartialList] {
        let fixture = Fixture::new(hold).await;
        let result = fixture.verify().await;
        assert!(result.is_err(), "{hold:?}");
        assert!(fixture.calls().iter().all(|(method, path)| {
            (!path.contains("persistentvolumeclaims") || *method == Method::GET)
                && !path.ends_with("/persistentvolumeclaims")
        }));
    }
}

#[tokio::test]
async fn migrated_home_recovery_keeps_every_recorded_allocation_coordinate() {
    use mongodb::bson::doc;

    let fixture = Fixture::new(Hold::None).await;
    let confirmed = RecoveredHome {
        target: HomeReleaseTarget::Confirmed(Box::new(HomeTarget {
            allocation_id: ALLOCATION.into(),
            allocation_uid: "original-sandbox".into(),
            home: fixture.attachment.request.clone(),
            receipt: Some(fixture.attachment.receipt.clone()),
        })),
        reservation_operation: Some("original-allocation".into()),
    };
    let binding = doc! {
        "runtime_id": format!("agent-sandbox:{ALLOCATION}:original-sandbox"),
        "provision_generation": 1_i64,
    };
    let reservation = doc! {"operation_id": "original-allocation", "generation": 1_i64};
    for recorded in [
        doc! {"legacy_runtime": &binding},
        doc! {"legacy_runtime_provision": &reservation},
        doc! {"legacy_runtime": &binding, "legacy_runtime_provision": &reservation},
    ] {
        verify_migrated_target(&recorded, &confirmed).unwrap();
    }
    let unresolved = RecoveredHome {
        target: HomeReleaseTarget::Reservation(Box::new(NativePoolCleanup {
            request: fixture.original.request.clone(),
            claim: None,
            members: Vec::new(),
        })),
        reservation_operation: Some("original-allocation".into()),
    };
    let replacement_attempt = RecoveredHome {
        target: confirmed.target.clone(),
        reservation_operation: Some("different-attempt".into()),
    };
    for (recorded, target) in [
        (
            doc! {"legacy_runtime": &binding, "legacy_runtime_provision": &reservation},
            &unresolved,
        ),
        (
            doc! {"legacy_runtime_provision": {"operation_id": "different-attempt", "generation": 2_i64}},
            &confirmed,
        ),
        (
            doc! {"legacy_runtime": {"runtime_id": format!("agent-sandbox:{ALLOCATION}:replacement-uid")}},
            &confirmed,
        ),
        (
            doc! {"legacy_runtime": {"runtime_id": format!("agent-sandbox:{ALLOCATION}:")}},
            &confirmed,
        ),
        (
            doc! {"legacy_runtime_provision": &reservation},
            &replacement_attempt,
        ),
    ] {
        assert_eq!(
            verify_migrated_target(&recorded, target),
            Err(HomeReleaseFailure::Permanent(
                AttemptError::AuthorityMismatch
            ))
        );
    }
}

#[tokio::test]
async fn migrated_home_only_requires_every_stored_provider_coordinate() {
    use mongodb::bson::doc;

    let fixture = Fixture::new(Hold::None).await;
    let request = bson::serialize_to_document(&fixture.attachment.request).unwrap();
    let receipt = bson::serialize_to_document(&fixture.attachment.receipt).unwrap();
    let cleanup = bson::serialize_to_document(&fixture.original).unwrap();
    let claim = cleanup.get_document("claim").unwrap();
    let stored = doc! {
        "legacy_home": {
            "request": &request,
            "native_pool": {
                "request": cleanup.get_document("request").unwrap(),
                "claim": claim, "cleanup": cleanup.clone(),
            },
            "receipt": &receipt,
        },
    };
    let confirmed = HomeReleaseTarget::Confirmed(Box::new(HomeTarget {
        allocation_id: ALLOCATION.into(),
        allocation_uid: "original-sandbox".into(),
        home: fixture.attachment.request.clone(),
        receipt: Some(fixture.attachment.receipt.clone()),
    }));
    for target in [
        confirmed,
        HomeReleaseTarget::Reservation(Box::new(fixture.original.clone())),
    ] {
        let recovered = RecoveredHome {
            target,
            reservation_operation: None,
        };
        verify_migrated_target(&stored, &recovered).unwrap();
        let mutations = doc! {
            "request.policy.capacity_gib": 32_i32,
            "request.scope": "b".repeat(64),
            "receipt.request_sha256": "b".repeat(64),
            "receipt.native_authority.claim.uid": "replacement-claim",
            "receipt.native_authority.sandbox_uid": "replacement-member",
            "receipt.native_authority.pvc_uid": "replacement-pvc",
            "native_pool.request.pool.uid": "replacement-pool",
            "native_pool.cleanup.members": [{"name": "unrecorded-member", "uid": "unrecorded-uid"}],
        };
        for (path, value) in mutations {
            let (parent, field) = path.rsplit_once('.').unwrap();
            let mut changed = stored.clone();
            let mut record = changed.get_document_mut("legacy_home").unwrap();
            for key in parent.split('.') {
                record = record.get_document_mut(key).unwrap();
            }
            record.insert(field, value);
            assert_eq!(
                verify_migrated_target(&changed, &recovered),
                Err(AUTHORITY_MISMATCH),
                "{path}"
            );
        }
    }
    assert!(fixture.calls().is_empty());
}

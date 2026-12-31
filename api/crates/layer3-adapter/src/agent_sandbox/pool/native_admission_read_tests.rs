use super::{
    fixture::{prefix, Fixture},
    home_tests::{adopted, assigned_spec_with_member, MEMBER, VOLUME},
    network_policy_tests,
    read_fixture::{failure, Gate, Reads},
    runtime_tests, tests, NativeFsGroupChangePolicy, NativePoolClaim,
};
use crate::{
    agent_sandbox::AgentSandboxClient, provider::ProviderSandboxRequest, AdapterError,
    HomeVolumeAttachment, HomeVolumeMode, HomeVolumeScope,
};
use serde_json::json;
use std::{collections::BTreeMap, time::Duration};

struct Admission {
    fixture: Fixture,
    claim: NativePoolClaim,
    home: HomeVolumeAttachment,
    request: ProviderSandboxRequest,
}

impl Admission {
    async fn new(mode: HomeVolumeMode) -> Self {
        Self::with_member(mode, false).await
    }

    async fn with_member(mode: HomeVolumeMode, cold_member: bool) -> Self {
        let mut fixture = Fixture::new().await;
        fixture.client.config.template_network_policy =
            Some(network_policy_tests::policy("10.254.0.0/16"));
        let mut spec = tests::spec();
        spec.home.mode = mode;
        if spec.home.is_native_vct() {
            spec.home.template_name.clear();
            spec.home.template_generation.clear();
            fixture.client.config.template_fs_group_change_policy =
                Some(NativeFsGroupChangePolicy::OnRootMismatch);
        }
        spec.image.labels.insert(
            crate::runtime_bootstrap::RUNTIME_HOME_LAYOUT_LABEL.into(),
            "2".into(),
        );
        let claim = assigned_spec_with_member(&fixture, &spec, cold_member).await;
        let home = adopted(&fixture, &claim).await;
        let request = runtime_tests::request(&home, 1);
        Self {
            fixture,
            claim,
            home,
            request,
        }
    }

    fn paths(&self) -> [String; 5] {
        [
            format!(
                "{}/sandboxtemplates/{}",
                prefix(),
                self.claim.request.pool.template_name
            ),
            format!(
                "{}/sandboxwarmpools/{}",
                prefix(),
                self.claim.request.pool.name
            ),
            format!("{}/sandboxclaims/{}", prefix(), self.claim.name),
            MEMBER.into(),
            VOLUME.into(),
        ]
    }

    fn client(&self, reads: &Reads) -> AgentSandboxClient {
        AgentSandboxClient::new(
            reads.client.clone(),
            self.fixture.client.config.clone(),
            "fixture",
        )
        .unwrap()
    }
}

async fn pre_bind_startup_error(
    restart_count: i32,
    exit_code: Option<i32>,
    read_uid: &str,
    cold_member: bool,
    pod_created: &str,
    running_member_generation: Option<i64>,
) -> AdapterError {
    const CLAIM_CREATED: &str = "2026-11-17T00:00:00Z";
    const PODS: &str = "/api/v1/namespaces/cma-test/pods";
    let admission = Admission::with_member(HomeVolumeMode::NativeVctFullHomeV2, cold_member).await;
    let name = admission.claim.sandbox_name.as_deref().unwrap();
    let pod_path = format!("{PODS}/{name}");
    let mut member = admission.fixture.row("sandboxes", name);
    member["metadata"]["creationTimestamp"] = json!(CLAIM_CREATED);
    member["status"]["conditions"][0]["status"] = json!("False");
    admission
        .fixture
        .edit("sandboxclaims", &admission.claim.name, |claim| {
            claim["metadata"]["creationTimestamp"] = json!(CLAIM_CREATED);
        });
    let mut pod = json!({
        "apiVersion": "v1", "kind": "Pod",
        "metadata": {
            "name": name, "namespace": "cma-test", "uid": "original-pod",
            "creationTimestamp": pod_created,
            "labels": {
                "cma/control-plane": "cma-test",
                "agents.x-k8s.io/sandbox-name-hash": super::super::pods::name_hash(name)
            },
            "ownerReferences": [{
                "apiVersion": "agents.x-k8s.io/v1beta1", "kind": "Sandbox", "name": name,
                "uid": "member-uid", "controller": true
            }]
        },
        "status": {"containerStatuses": [{
            "name": "runtime", "image": "runtime", "imageID": "image", "ready": false,
            "restartCount": restart_count,
            "state": {"waiting": {"reason": "CrashLoopBackOff"}}
        }]}
    });
    if let Some(exit_code) = exit_code {
        pod["status"]["containerStatuses"][0]["lastState"] = json!({"terminated": {
            "exitCode": exit_code, "reason": "Error", "containerID": "containerd://last",
            "finishedAt": "2026-11-17T00:00:02Z"
        }});
    }
    if let Some(observed_generation) = running_member_generation {
        member["status"]["conditions"][0]["observedGeneration"] = json!(observed_generation);
        pod["status"]["phase"] = json!("Running");
        pod["status"]["podIP"] = json!("10.244.0.2");
        pod["status"]["containerStatuses"][0]["containerID"] = json!("containerd://original");
        pod["status"]["containerStatuses"][0]["state"] =
            json!({"running": {"startedAt": pod_created}});
    }
    let candidate = pod.clone();
    pod["metadata"]["uid"] = json!(read_uid);
    {
        let mut state = admission.fixture.state.lock().unwrap();
        state.rows.insert(
            format!("/apis/agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxes/{name}"),
            member,
        );
        state
            .read_replies
            .push_back((pod_path.clone(), 200, candidate));
        state.read_replies.push_back((pod_path.clone(), 200, pod));
        state.calls.clear();
    }
    let client = AgentSandboxClient::new(
        admission.fixture.kubernetes.clone(),
        admission.fixture.client.config.clone(),
        "fixture",
    )
    .unwrap();
    let error = client
        .admit_pool_runtime(&admission.claim, &admission.home, &admission.request)
        .await
        .unwrap_err();
    let calls = admission.fixture.state.lock().unwrap().calls.clone();
    assert!(!calls.iter().any(|(call, _)| call == &format!("GET {PODS}")));
    assert!(calls.iter().all(|(call, _)| call.starts_with("GET ")));
    let pod_reads = calls
        .iter()
        .filter(|(call, _)| call == &format!("GET {pod_path}"))
        .count();
    if cold_member {
        assert_eq!(
            pod_reads, 2,
            "termination evidence must capture UID then re-verify by direct GET"
        );
    } else {
        assert_eq!(pod_reads, 0);
    }
    error
}

#[tokio::test]
async fn pre_bind_exit_two_exhausts_the_budget_on_the_third_start() {
    assert!(matches!(
        pre_bind_startup_error(
            1,
            Some(2),
            "original-pod",
            true,
            "2026-11-17T00:00:00Z",
            None
        )
        .await,
        AdapterError::Unavailable(_)
    ));
    assert_eq!(
        pre_bind_startup_error(
            2,
            Some(2),
            "original-pod",
            true,
            "2026-11-17T00:00:00Z",
            None
        )
        .await,
        AdapterError::RuntimeStartupHold(crate::RuntimeStartupFailure::new(
            crate::RuntimeStartupFailureClass::ExitedBeforeServing,
            3,
        ))
    );
}

#[tokio::test]
async fn pre_bind_unready_member_without_termination_remains_retryable() {
    assert!(matches!(
        pre_bind_startup_error(2, None, "original-pod", true, "2026-11-17T00:00:00Z", None).await,
        AdapterError::Unavailable(_)
    ));
}

#[tokio::test]
async fn pre_bind_termination_from_a_replaced_pod_is_ignored() {
    assert!(matches!(
        pre_bind_startup_error(
            2,
            Some(2),
            "replaced-pod",
            true,
            "2026-11-17T00:00:00Z",
            None
        )
        .await,
        AdapterError::Unavailable(_)
    ));
}

#[tokio::test]
async fn pre_bind_prewarmed_restarts_do_not_exhaust_the_current_claim_budget() {
    for cold_member in [false, true] {
        assert!(matches!(
            pre_bind_startup_error(
                2,
                Some(2),
                "original-pod",
                cold_member,
                "2026-11-16T23:59:55Z",
                None,
            )
            .await,
            AdapterError::Unavailable(_)
        ));
    }
}

#[tokio::test]
async fn pre_bind_running_pending_is_bound_to_the_exact_pod_and_member_generation() {
    use crate::agent_sandbox::NativeClaimGuardReason::RunningMemberPending;

    let original_created = "2026-11-17T00:00:00Z";
    assert_eq!(
        pre_bind_startup_error(0, None, "original-pod", true, original_created, Some(1)).await,
        AdapterError::NativeClaimNotReady(RunningMemberPending),
    );
    for (pod_uid, generation) in [("replaced-pod", 1), ("original-pod", 0)] {
        assert_eq!(
            pre_bind_startup_error(0, None, pod_uid, true, original_created, Some(generation))
                .await,
            AdapterError::Unavailable("native pool member is not ready".into()),
        );
    }
}

#[tokio::test]
async fn native_admission_policy_and_home_reads_start_together_and_stay_fresh() {
    for mode in [
        HomeVolumeMode::NativeVctEmptyV1,
        HomeVolumeMode::NativeVctFullHomeV2,
    ] {
        let admission = Admission::new(mode).await;
        let expected = runtime_tests::client(&admission.fixture, false)
            .admit_pool_runtime(&admission.claim, &admission.home, &admission.request)
            .await
            .unwrap();
        let gates: BTreeMap<_, _> = admission
            .paths()
            .into_iter()
            .map(|p| (p, Gate::new()))
            .collect();
        let reads = Reads::new(&admission.fixture, BTreeMap::new(), gates.clone());
        let client = admission.client(&reads);
        let replay = client.clone();
        let claim = admission.claim.clone();
        let home = admission.home.clone();
        let request = admission.request.clone();
        let task =
            tokio::spawn(async move { client.admit_pool_runtime(&claim, &home, &request).await });
        // Neither policy nor graph can finish until all five reads have started.
        for gate in gates.values() {
            gate.wait().await;
        }
        assert_eq!(reads.calls.lock().unwrap().len(), 5);
        assert!(!task.is_finished());
        for gate in gates.values() {
            gate.respond();
        }
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(2), task)
                .await
                .unwrap()
                .unwrap()
                .unwrap(),
            expected
        );
        assert_eq!(
            replay
                .admit_pool_runtime(&admission.claim, &admission.home, &admission.request)
                .await
                .unwrap(),
            expected
        );
        let calls = reads.calls.lock().unwrap();
        assert_eq!(
            calls.len(),
            10,
            "each admission must repeat both fresh proofs"
        );
        for path in admission.paths() {
            assert_eq!(calls.iter().filter(|call| *call == &path).count(), 2);
        }
    }
}

#[tokio::test]
async fn native_admission_awaits_both_proofs_and_keeps_policy_error_precedence() {
    let admission = Admission::new(HomeVolumeMode::NativeVctFullHomeV2).await;
    let paths = admission.paths();
    for policy_first in [false, true] {
        let gates: BTreeMap<_, _> = paths.iter().map(|p| (p.clone(), Gate::new())).collect();
        let reads = Reads::new(
            &admission.fixture,
            BTreeMap::from([
                (paths[0].clone(), failure(429)),
                (paths[2].clone(), failure(403)),
            ]),
            gates.clone(),
        );
        let client = admission.client(&reads);
        let claim = admission.claim.clone();
        let home = admission.home.clone();
        let request = admission.request.clone();
        let mut task =
            tokio::spawn(async move { client.admit_pool_runtime(&claim, &home, &request).await });
        for gate in gates.values() {
            gate.wait().await;
        }
        for (index, path) in paths.iter().enumerate() {
            if (index < 2) == policy_first {
                gates[path].respond();
            }
        }
        assert!(tokio::time::timeout(Duration::from_millis(25), &mut task)
            .await
            .is_err());
        for (index, path) in paths.iter().enumerate() {
            if (index < 2) != policy_first {
                gates[path].respond();
            }
        }
        let error = tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err();
        assert!(
            matches!(error, AdapterError::AtCapacity(_)),
            "policy must precede the forbidden graph: {error:?}"
        );
        assert_eq!(reads.calls.lock().unwrap().len(), 5);
    }
}

#[tokio::test]
async fn native_admission_refuses_either_live_proof_without_publishing() {
    let admission = Admission::new(HomeVolumeMode::NativeVctFullHomeV2).await;
    for path in admission.paths() {
        let reads = Reads::new(
            &admission.fixture,
            BTreeMap::from([(path.clone(), failure(403))]),
            BTreeMap::new(),
        );
        assert!(
            matches!(
                admission
                    .client(&reads)
                    .admit_pool_runtime(&admission.claim, &admission.home, &admission.request)
                    .await,
                Err(AdapterError::Rejected(_))
            ),
            "{path}"
        );
        // Reads rejects any write; both independent proofs still observe once.
        assert_eq!(reads.calls.lock().unwrap().len(), 5, "{path}");
    }
}

#[tokio::test]
async fn native_admission_rejects_local_origin_and_request_changes_before_reads() {
    let admission = Admission::new(HomeVolumeMode::NativeVctFullHomeV2).await;
    for change in [
        "original_uid",
        "original_name",
        "assignment",
        "origin",
        "receipt",
        "scope",
        "generation",
        "image",
        "mount",
        "sandbox",
        "home_identity",
    ] {
        let mut claim = admission.claim.clone();
        let mut home = admission.home.clone();
        let mut request = admission.request.clone();
        match change {
            "original_uid" => claim.uid = "different-claim".into(),
            "original_name" => claim.name = "different-claim".into(),
            "assignment" => claim.sandbox_name = Some("different-member".into()),
            "origin" => {
                home.receipt.native_authority.as_mut().unwrap().claim.name =
                    "different-claim".into()
            }
            "receipt" => home.receipt.request_sha256 = "invalid".into(),
            "scope" => {
                home.request.scope = Some(
                    HomeVolumeScope::from_authority(
                        "native-vct-empty-v1",
                        &["foreign", "cma-test", "cma-test"],
                    )
                    .unwrap(),
                );
                home.receipt
                    .native_authority
                    .as_mut()
                    .unwrap()
                    .claim
                    .request
                    .home = home.request.clone();
                home.receipt.request_sha256 = home.request.computed_sha256();
                claim.request.home = home.request.clone();
                request = runtime_tests::request(&home, 1);
            }
            "generation" => request = runtime_tests::request(&home, 2),
            "image" => request.image.uri = "different-image".into(),
            "mount" => request.volumes[0].pvc.claim_name = "different-home".into(),
            "sandbox" => {
                request
                    .metadata
                    .insert("cma/sandbox".into(), "different-sandbox".into());
            }
            "home_identity" => {
                request
                    .metadata
                    .insert("cma/home-identity".into(), "different-home".into());
            }
            _ => unreachable!(),
        }
        let reads = Reads::new(&admission.fixture, BTreeMap::new(), BTreeMap::new());
        assert!(
            admission
                .client(&reads)
                .admit_pool_runtime(&claim, &home, &request)
                .await
                .is_err(),
            "{change}"
        );
        assert!(reads.calls.lock().unwrap().is_empty(), "{change}");
    }
}

#[tokio::test]
async fn legacy_admission_keeps_policy_before_home_and_generation_validation() {
    let admission = Admission::new(HomeVolumeMode::default()).await;
    let expected = runtime_tests::client(&admission.fixture, false)
        .admit_pool_runtime(&admission.claim, &admission.home, &admission.request)
        .await
        .unwrap();
    let paths = admission.paths();
    let gates: BTreeMap<_, _> = paths[..3]
        .iter()
        .map(|p| (p.clone(), Gate::new()))
        .collect();
    let volume = admission.fixture.state.lock().unwrap().rows[VOLUME].clone();
    let reads = Reads::new(
        &admission.fixture,
        BTreeMap::from([(
            "/api/v1/namespaces/cma-test/persistentvolumeclaims".into(),
            (
                200,
                json!({"apiVersion":"v1","kind":"PersistentVolumeClaimList","metadata":{"resourceVersion":"1"},"items":[volume]}),
            ),
        )]),
        gates.clone(),
    );
    let client = admission.client(&reads);
    let claim = admission.claim.clone();
    let home = admission.home.clone();
    let request = admission.request.clone();
    let task =
        tokio::spawn(async move { client.admit_pool_runtime(&claim, &home, &request).await });
    gates[&paths[0]].wait().await;
    gates[&paths[1]].wait().await;
    assert_eq!(reads.calls.lock().unwrap().len(), 2);
    assert!(!task.is_finished());
    gates[&paths[0]].respond();
    gates[&paths[1]].respond();
    gates[&paths[2]].wait().await;
    gates[&paths[2]].respond();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
        expected
    );

    let reads = Reads::new(
        &admission.fixture,
        BTreeMap::from([(paths[0].clone(), failure(429))]),
        BTreeMap::new(),
    );
    let request = runtime_tests::request(&admission.home, 2);
    assert!(matches!(
        admission
            .client(&reads)
            .admit_pool_runtime(&admission.claim, &admission.home, &request)
            .await,
        Err(AdapterError::AtCapacity(_))
    ));
    assert_eq!(
        reads.calls.lock().unwrap().len(),
        2,
        "legacy policy error must still precede generation validation and home reads"
    );
}

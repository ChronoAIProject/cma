use crate::hosted::RetainedStartupPolicyRequest;
use super::*;
use crate::agent_sandbox::native::pool::runtime_upgrade::{
    replace_image, RuntimeUpgradeProof, UPGRADE_ANNOTATION,
};
use cma_sandbox_contract::runtime_startup_policy::{RetainedStartupPolicyPredecessor, RetainedStartupPolicyUpgrade};
use crate::{hosted, provider_request_digest};

const PODS: &str = "/api/v1/namespaces/cma-test/pods";

async fn predecessor(fixture: &Resume) -> crate::Result<RetainedStartupPolicyPredecessor> {
    client(&fixture.fixture, true)
        .observe_retained_startup_policy_predecessor(
            &fixture.handle,
            &fixture.previous,
            &fixture.home,
        )
        .await
}

async fn dispatch(
    fixture: &Resume,
    admission: &RetainedStartupPolicyUpgrade<'_>,
) -> crate::Result<()> {
    client(&fixture.fixture, true)
        .upgrade_retained_startup_policy(
            &fixture.handle,
            &fixture.previous,
            &fixture.home,
            admission,
        )
        .await
}

async fn historical_fixture() -> Resume {
    use crate::agent_sandbox::native::pool::{model, NATIVE_HOME_ANNOTATION};
    use kube::ResourceExt as _;

    let mut fixture = Resume::new().await;
    let origin = fixture
        .home
        .receipt
        .native_authority
        .as_deref_mut()
        .unwrap();
    let pool = &mut origin.claim.request.pool;
    pool.spec
        .image
        .labels
        .insert(cma_runtime_wire::capabilities::RUNTIME_CONTRACT_LABEL.into(), "3".into());
    let config = &fixture.fixture.client.config;
    let template = model::template(config, &pool.spec).unwrap();
    pool.config_sha256 = model::recorded_digest(config, &pool.spec).unwrap();
    pool.name = model::pool_name(&pool.config_sha256);
    pool.template_name = template.name_any();
    let pool_label = pool.config_sha256[..52].to_owned();
    let mut spec = model::sandbox_spec(&template, pool);
    spec["operatingMode"] = json!("Running");
    let spec_digest = crate::provider_request_digest(&spec).unwrap();
    spec["operatingMode"] = json!("Suspended");
    let origin_json = serde_json::to_string(origin).unwrap();
    let claim = model::claim(config, &origin.claim.request).unwrap();
    let mut annotations = claim.metadata.annotations.unwrap();
    annotations.insert(NATIVE_HOME_ANNOTATION.into(), origin_json.clone());
    fixture.previous = request(&fixture.home, 1);
    {
        let mut state = fixture.fixture.state.lock().unwrap();
        let claim_row = state.rows.get_mut(&fixture.claim_path).unwrap();
        claim_row["metadata"]["annotations"] = json!(annotations);
        claim_row["spec"] = claim.data["spec"].clone();
        state.rows.get_mut(VOLUME).unwrap()["metadata"]["labels"]["cma/pool-config"] =
            json!(pool_label);
        let member = state.rows.get_mut(MEMBER).unwrap();
        member["spec"] = spec;
        member["metadata"]["annotations"][NATIVE_HOME_ANNOTATION] = json!(origin_json);
        member["metadata"]["annotations"]["cma/agent-sandbox-spec"] = json!(spec_digest);
        let home = fixture.home.identity().unwrap();
        member["metadata"]["annotations"]["cma/home-identity"] = json!(home);
    }
    fixture
}

fn historical_request(
    mut request: ProviderSandboxRequest,
    policy: Option<bool>,
) -> ProviderSandboxRequest {
    request
        .env
        .insert("CHRONO_RUNTIME_CONTRACT".into(), "3".into());
    request
        .metadata
        .insert("cma/runtime-contract".into(), "3".into());
    match policy {
        Some(policy) => request
            .env
            .insert(hosted::JOURNAL_RECOVERY.into(), policy.to_string()),
        None => request.env.remove(hosted::JOURNAL_RECOVERY),
    };
    request.metadata.remove("cma/spec-sha256");
    let fingerprint = hosted::provider_request_fingerprint(&request).unwrap();
    request
        .metadata
        .insert("cma/spec-sha256".into(), fingerprint);
    request
}

#[tokio::test]
async fn retained_upgrade_verifies_all_historical_journal_policies_and_replays() {
    for policy in [None, Some(false), Some(true)] {
        let fixture = historical_fixture().await;
        let historical = historical_request(fixture.previous.clone(), policy);
        let fingerprint = &historical.metadata["cma/spec-sha256"];
        let digest = provider_request_digest(&historical).unwrap();
        {
            let mut state = fixture.fixture.state.lock().unwrap();
            let annotations = &mut state.rows.get_mut(MEMBER).unwrap()["metadata"]["annotations"];
            annotations["cma/runtime-contract"] = json!("3");
            annotations["cma/native-runtime-request-sha256"] = json!(digest);
            annotations["cma/spec-sha256"] = json!("tampered");
        }
        assert!(
            matches!(predecessor(&fixture).await, Err(crate::AdapterError::Rejected(message))
            if message == "Sandbox identity conflicts with its creation request")
        );
        fixture.no_writes();
        {
            let mut state = fixture.fixture.state.lock().unwrap();
            state.rows.get_mut(MEMBER).unwrap()["metadata"]["annotations"]["cma/spec-sha256"] =
                json!(fingerprint);
        }
        let observed = predecessor(&fixture).await.unwrap();
        assert_eq!(observed.request_sha256, digest);
        assert_eq!(observed.journal_recovery, policy.unwrap_or_default());
        fixture.no_writes();

        let image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
        let admission = RetainedStartupPolicyUpgrade {
            operation_id: "retained-policy-operation",
            predecessor: &observed,
            target_image: &image,
            successor_generation: 2,
            journal_recovery: false,
        };
        assert_lost_reply_replays(&fixture, &historical, &admission).await;
    }
}

#[tokio::test]
async fn historical_stopped_render_requires_both_original_digests() {
    let fixture = historical_fixture().await;
    let home = &fixture.home;
    let origin = home.receipt.native_authority.as_deref().unwrap();
    let pools = &fixture.fixture.client;
    let request = historical_request(fixture.previous.clone(), None);
    let mut member = fixture.fixture.state.lock().unwrap().rows[MEMBER].clone();
    let digest_key = "cma/native-runtime-request-sha256";
    member["metadata"]["annotations"][digest_key] =
        json!(provider_request_digest(&request).unwrap());
    let member: kube::api::DynamicObject = serde_json::from_value(member).unwrap();
    assert!(pools
        .runtime_desired_for_stopped_member(origin, home, &request, "warm-member", &member)
        .is_ok());

    let mut wrong_request = request.clone();
    wrong_request
        .metadata
        .insert("cma/spec-sha256".into(), "x".repeat(43));
    let mut matching_wrong_member = member.clone();
    matching_wrong_member
        .metadata
        .annotations
        .as_mut()
        .unwrap()
        .insert(
            digest_key.into(),
            provider_request_digest(&wrong_request).unwrap(),
        );
    assert!(matches!(
        pools.runtime_desired_for_stopped_member(origin, home, &wrong_request, "warm-member", &matching_wrong_member),
        Err(crate::AdapterError::Rejected(message)) if message == "stopped Sandbox historical request changed"
    ));

    let mut wrong_member = member;
    wrong_member
        .metadata
        .annotations
        .as_mut()
        .unwrap()
        .remove(digest_key);
    assert!(matches!(
        pools.runtime_desired_for_stopped_member(origin, home, &request, "warm-member", &wrong_member),
        Err(crate::AdapterError::Rejected(message)) if message == "stopped Sandbox historical request changed"
    ));
    fixture.no_writes();
}

async fn assert_lost_reply_replays(
    fixture: &Resume,
    previous: &ProviderSandboxRequest,
    admission: &RetainedStartupPolicyUpgrade<'_>,
) -> serde_json::Value {
    let next = previous
        .retained_startup_policy_successor(admission.target_image, admission.successor_generation)
        .unwrap();
    let patch = format!("PATCH {MEMBER}");
    fixture
        .fixture
        .state
        .lock()
        .unwrap()
        .lose
        .push(patch.clone());
    assert!(dispatch(fixture, admission).await.is_err());
    let proof = {
        let mut state = fixture.fixture.state.lock().unwrap();
        assert_eq!(
            state
                .calls
                .iter()
                .filter(|(call, _)| call == &patch)
                .count(),
            1
        );
        let member = state.rows.get_mut(MEMBER).unwrap();
        let annotations = &member["metadata"]["annotations"];
        assert_eq!(
            annotations["cma/runtime-contract"],
            cma_runtime_wire::runtime_versions::RUNTIME_CONTRACT_VERSION
        );
        assert_eq!(
            annotations["cma/native-runtime-request-sha256"],
            provider_request_digest(&next).unwrap()
        );
        assert_eq!(
            annotations["cma/spec-sha256"],
            next.metadata["cma/spec-sha256"]
        );
        assert!(!next.env.contains_key(hosted::JOURNAL_RECOVERY));
        let proof: serde_json::Value =
            serde_json::from_str(annotations[UPGRADE_ANNOTATION].as_str().unwrap()).unwrap();
        assert_eq!(proof["version"], 3);
        member["metadata"]["resourceVersion"] = json!("42");
        state.calls.clear();
        proof
    };
    dispatch(fixture, admission).await.unwrap();
    fixture.no_writes();
    proof
}

fn record_version_two(
    fixture: &Resume,
    original: &ProviderSandboxRequest,
    historical: &ProviderSandboxRequest,
    policy: bool,
) -> String {
    let origin = fixture.home.receipt.native_authority.as_deref().unwrap();
    let digest = provider_request_digest(historical).unwrap();
    // Build the persisted v2 shape directly. The current writer emits v3.
    let proof = json!({
        "version": 2,
        "origin_sha256": provider_request_digest(origin).unwrap(),
        "previous_image": original.image.uri,
        "previous_generation": 1,
        "previous_request_sha256": provider_request_digest(original).unwrap(),
        "image": historical.image.uri,
        "generation": 2,
        "request_sha256": digest,
        "previous_proof_sha256": null,
        "retained_policy": {
            "operation_id": "historical-retained-policy-operation",
            "predecessor_resource_version": "38",
            "journal_recovery": policy,
        },
    });
    let mut state = fixture.fixture.state.lock().unwrap();
    let member = state.rows.get_mut(MEMBER).unwrap();
    let mut spec = member["spec"].clone();
    replace_image(&mut spec, &historical.image.uri).unwrap();
    spec["operatingMode"] = json!("Running");
    let spec_digest = provider_request_digest(&spec).unwrap();
    spec["operatingMode"] = json!("Suspended");
    member["spec"] = spec;
    let annotations = member["metadata"]["annotations"].as_object_mut().unwrap();
    for (key, value) in &historical.metadata {
        annotations.insert(key.clone(), json!(value));
    }
    annotations.insert("cma/agent-sandbox-spec".into(), json!(spec_digest));
    annotations.insert("cma/native-runtime-request-sha256".into(), json!(digest));
    annotations.insert(UPGRADE_ANNOTATION.into(), json!(proof.to_string()));
    provider_request_digest(&serde_json::from_value::<RuntimeUpgradeProof>(proof).unwrap()).unwrap()
}

#[tokio::test]
async fn retained_upgrade_reads_version_two_proofs_and_refuses_changed_policy() {
    for policy in [false, true] {
        let mut fixture = historical_fixture().await;
        let original = historical_request(fixture.previous.clone(), None);
        let prior_image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
        fixture.previous = original
            .retained_startup_policy_successor(&prior_image, 2)
            .unwrap();
        let historical = historical_request(fixture.previous.clone(), Some(policy));
        let prior_digest = record_version_two(&fixture, &original, &historical, policy);
        let observed = predecessor(&fixture).await.unwrap();
        assert_eq!(observed.generation, 2);
        assert_eq!(observed.image, prior_image);
        assert_eq!(
            observed.request_sha256,
            provider_request_digest(&historical).unwrap()
        );
        assert_eq!(observed.journal_recovery, policy);
        fixture.no_writes();

        let target_image = format!("registry.example/runtime@sha256:{}", "c".repeat(64));
        let admission = RetainedStartupPolicyUpgrade {
            operation_id: "retained-policy-operation",
            predecessor: &observed,
            target_image: &target_image,
            successor_generation: 3,
            journal_recovery: false,
        };
        for changed in [None, Some(!policy)] {
            let changed_request = historical_request(fixture.previous.clone(), changed);
            record_version_two(&fixture, &original, &changed_request, policy);
            let changed_predecessor = RetainedStartupPolicyPredecessor {
                request_sha256: provider_request_digest(&changed_request).unwrap(),
                journal_recovery: changed.unwrap_or_default(),
                ..observed.clone()
            };
            let inspection_error = predecessor(&fixture).await.unwrap_err();
            let dispatch_error = dispatch(
                &fixture,
                &RetainedStartupPolicyUpgrade {
                    predecessor: &changed_predecessor,
                    ..admission
                },
            )
            .await
            .unwrap_err();
            for error in [inspection_error, dispatch_error] {
                assert!(matches!(error, crate::AdapterError::Rejected(message)
                    if message == "runtime request differs from its explicit image upgrade"));
            }
            fixture.no_writes();
        }
        assert_eq!(
            record_version_two(&fixture, &original, &historical, policy),
            prior_digest
        );
        let new_proof = assert_lost_reply_replays(&fixture, &historical, &admission).await;
        assert_eq!(new_proof["previous_proof_sha256"], prior_digest);
    }
}

#[tokio::test]
async fn retained_policy_upgrade_rejects_a_changed_predecessor_version() {
    let fixture = Resume::new().await;
    let observed = predecessor(&fixture).await.unwrap();
    assert_eq!(observed.generation, 1);
    assert_eq!(observed.image, fixture.previous.image.uri);
    assert_eq!(observed.home_identity, fixture.home.identity().unwrap());
    assert!(!observed.journal_recovery);
    fixture.no_writes();
    let admission = RetainedStartupPolicyUpgrade {
        operation_id: "retained-policy-operation",
        predecessor: &observed,
        target_image: &fixture.previous.image.uri,
        successor_generation: 2,
        journal_recovery: true,
    };
    fixture
        .fixture
        .state
        .lock()
        .unwrap()
        .rows
        .get_mut(MEMBER)
        .unwrap()["metadata"]["resourceVersion"] = json!("42");
    let error = dispatch(&fixture, &admission).await.unwrap_err();
    assert!(matches!(error, crate::AdapterError::Rejected(message)
        if message == "retained startup policy predecessor changed after admission"));
    fixture.no_writes();
}

#[tokio::test]
async fn retained_policy_upgrade_replays_an_exact_lost_ack_after_version_advance() {
    let fixture = Resume::new().await;
    let observed = predecessor(&fixture).await.unwrap();
    let mut admission = RetainedStartupPolicyUpgrade {
        operation_id: "retained-policy-operation",
        predecessor: &observed,
        target_image: &fixture.previous.image.uri,
        successor_generation: 2,
        journal_recovery: true,
    };
    let proof = assert_lost_reply_replays(&fixture, &fixture.previous, &admission).await;
    assert_eq!(
        proof["retained_policy"]["operation_id"],
        admission.operation_id
    );
    assert_eq!(proof["retained_policy"]["journal_recovery"], true);
    assert_eq!(
        proof["retained_policy"]["predecessor_resource_version"],
        observed.resource_version
    );
    let mut other_predecessor = observed.clone();
    other_predecessor.resource_version = "42".into();
    admission.predecessor = &other_predecessor;
    assert!(dispatch(&fixture, &admission).await.is_err());
    fixture.no_writes();
    admission.predecessor = &observed;
    admission.operation_id = "different-operation";
    assert!(dispatch(&fixture, &admission).await.is_err());
    fixture.no_writes();
}

#[tokio::test]
async fn retained_policy_refuses_an_owned_pod_even_without_its_tracking_label() {
    use crate::agent_sandbox::pods::TRACKING_LABEL;
    const POD: &str = "/api/v1/namespaces/cma-test/pods/warm-member";
    let fixture = Resume::new().await;
    let observed = predecessor(&fixture).await.unwrap();
    let admission = RetainedStartupPolicyUpgrade {
        operation_id: "retained-policy-operation",
        predecessor: &observed,
        target_image: &fixture.previous.image.uri,
        successor_generation: 2,
        journal_recovery: true,
    };
    for labels in [json!({}), json!({(TRACKING_LABEL): "different"})] {
        fixture.fixture.state.lock().unwrap().rows.insert(
            POD.into(),
            json!({"apiVersion":"v1","kind":"Pod","metadata":{
                "name":"warm-member","namespace":"cma-test","uid":"pod-uid",
                "labels": labels,
                "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1",
                    "kind":"Sandbox","name":"warm-member","uid":observed.uid}]
            }}),
        );
        let observation = predecessor(&fixture).await.unwrap_err();
        let mutation = dispatch(&fixture, &admission).await.unwrap_err();
        for error in [observation, mutation] {
            assert!(matches!(error, crate::AdapterError::Unavailable(message)
                if message == "native member Pods remain present"));
        }
        fixture.no_writes();
    }
    fixture.fixture.state.lock().unwrap().rows.remove(POD);
    dispatch(&fixture, &admission).await.unwrap();
}

#[tokio::test]
async fn retained_policy_parking_keeps_compute_stopped_and_replays_after_reply_loss() {
    let fixture = Resume::new().await;
    let observed = predecessor(&fixture).await.unwrap();
    let image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let admission = RetainedStartupPolicyUpgrade {
        operation_id: "retained-policy-park",
        predecessor: &observed,
        target_image: &image,
        successor_generation: 2,
        journal_recovery: false,
    };
    let adapter = client(&fixture.fixture, true);
    let park = || {
        adapter.park_retained_startup_policy(
            &fixture.handle,
            &fixture.previous,
            &fixture.home,
            &admission,
        )
    };
    let patch = format!("PATCH {MEMBER}");
    fixture
        .fixture
        .state
        .lock()
        .unwrap()
        .lose
        .push(patch.clone());
    assert!(park().await.is_err());
    {
        let mut state = fixture.fixture.state.lock().unwrap();
        let patches: Vec<_> = state
            .calls
            .iter()
            .filter(|(call, _)| call == &patch)
            .collect();
        assert_eq!(patches.len(), 1);
        assert_eq!(patches[0].1["spec"]["operatingMode"], "Suspended");
        let member = state.rows.get(MEMBER).unwrap();
        assert_eq!(member["spec"]["operatingMode"], "Suspended");
        assert_eq!(
            member["metadata"]["annotations"]["cma/runtime-generation"],
            "2"
        );
        let proof: serde_json::Value = serde_json::from_str(
            member["metadata"]["annotations"][UPGRADE_ANNOTATION]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(proof["image"], image);
        assert_eq!(
            proof["retained_policy"]["operation_id"],
            admission.operation_id
        );
        assert_eq!(proof["retained_policy"]["parked"], true);
        state.calls.clear();
    }
    park().await.unwrap();
    assert!(dispatch(&fixture, &admission).await.is_err());
    fixture.no_writes();

    fixture.fixture.state.lock().unwrap().rows.insert(
        format!("{PODS}/warm-member"),
        json!({"apiVersion":"v1","kind":"Pod","metadata":{
            "name":"warm-member","namespace":"cma-test","uid":"late-pod",
            "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1",
                "kind":"Sandbox","name":"warm-member","uid":observed.uid}]
        }}),
    );
    assert!(
        matches!(park().await, Err(crate::AdapterError::Unavailable(message))
        if message == "native member Pods remain present")
    );
    fixture.no_writes();
}

#[tokio::test]
async fn retained_policy_observation_refuses_a_concurrent_member_edit() {
    use super::super::read_fixture::Effects;

    let fixture = Resume::new().await;
    let gate = Gate::new();
    let effects = Effects::new(
        &fixture.fixture,
        BTreeMap::from([(format!("{PODS}/warm-member"), gate.clone())]),
    );
    let adapter = AgentSandboxClient::new(
        effects.client.clone(),
        fixture.fixture.client.config.clone(),
        "fixture",
    )
    .unwrap();
    let observe = adapter.observe_retained_startup_policy_predecessor(
        &fixture.handle,
        &fixture.previous,
        &fixture.home,
    );
    let edit = async {
        gate.wait().await;
        fixture
            .fixture
            .state
            .lock()
            .unwrap()
            .rows
            .get_mut(MEMBER)
            .unwrap()["metadata"]["resourceVersion"] = json!("42");
        gate.respond();
    };
    let (result, ()) = tokio::join!(observe, edit);
    let error = result.unwrap_err();
    assert!(matches!(error, crate::AdapterError::Unavailable(message)
        if message == "stopped Sandbox changed during observation"));
    effects.assert_read_only();
}

#[tokio::test]
async fn retained_policy_observation_rejects_a_failed_pod_read() {
    let fixture = Resume::new().await;
    let (_, adapter) = fixture.reads(
        BTreeMap::from([(
            format!("{PODS}/warm-member"),
            (
                500,
                json!({"apiVersion":"v1","kind":"Status","status":"Failure",
                    "reason":"InternalError","code":500,"message":"synthetic pod read failure"}),
            ),
        )]),
        BTreeMap::new(),
    );
    let error = adapter
        .observe_retained_startup_policy_predecessor(
            &fixture.handle,
            &fixture.previous,
            &fixture.home,
        )
        .await
        .unwrap_err();
    assert!(matches!(error, crate::AdapterError::Unavailable(_)));
}

#[tokio::test]
async fn retained_policy_upgrade_refuses_a_different_frozen_request() {
    let fixture = Resume::new().await;
    let mut observed = predecessor(&fixture).await.unwrap();
    observed.request_sha256 = "a".repeat(64);
    let admission = RetainedStartupPolicyUpgrade {
        operation_id: "retained-policy-operation",
        predecessor: &observed,
        target_image: &fixture.previous.image.uri,
        successor_generation: 2,
        journal_recovery: true,
    };
    let error = dispatch(&fixture, &admission).await.unwrap_err();
    assert!(matches!(error, crate::AdapterError::Rejected(message)
        if message == "retained startup policy predecessor differs from admission"));
    fixture.no_writes();
}

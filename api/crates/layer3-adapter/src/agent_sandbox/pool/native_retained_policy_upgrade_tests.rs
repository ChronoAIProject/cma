use super::*;
use crate::agent_sandbox::{RetainedStartupPolicyPredecessor, RetainedStartupPolicyUpgrade};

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
    use crate::agent_sandbox::pool::{model, NATIVE_HOME_ANNOTATION};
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
        .insert(crate::RUNTIME_CONTRACT_LABEL.into(), "3".into());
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

#[tokio::test]
async fn retained_upgrade_verifies_all_historical_journal_policies_and_replays() {
    use crate::{hosted, provider_request_digest};

    for policy in [None, Some(false), Some(true)] {
        let fixture = historical_fixture().await;
        let mut historical = fixture.previous.clone();
        historical
            .env
            .insert("CHRONO_RUNTIME_CONTRACT".into(), "3".into());
        historical
            .metadata
            .insert("cma/runtime-contract".into(), "3".into());
        if let Some(policy) = policy {
            historical
                .env
                .insert(hosted::JOURNAL_RECOVERY.into(), policy.to_string());
        }
        historical.metadata.remove("cma/spec-sha256");
        let fingerprint = hosted::provider_request_fingerprint(&historical).unwrap();
        historical
            .metadata
            .insert("cma/spec-sha256".into(), fingerprint.clone());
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
        let next = historical
            .retained_startup_policy_successor(&image, 2, false)
            .unwrap();
        fixture
            .fixture
            .state
            .lock()
            .unwrap()
            .lose
            .push(format!("PATCH {MEMBER}"));
        assert!(dispatch(&fixture, &admission).await.is_err());
        {
            let mut state = fixture.fixture.state.lock().unwrap();
            let patch = format!("PATCH {MEMBER}");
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
                crate::RUNTIME_CONTRACT_VERSION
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
            member["metadata"]["resourceVersion"] = json!("42");
            state.calls.clear();
        }
        dispatch(&fixture, &admission).await.unwrap();
        fixture.no_writes();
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
    fixture
        .fixture
        .state
        .lock()
        .unwrap()
        .lose
        .push(format!("PATCH {MEMBER}"));
    assert!(dispatch(&fixture, &admission).await.is_err());
    {
        let mut state = fixture.fixture.state.lock().unwrap();
        let row = state.rows.get_mut(MEMBER).unwrap();
        let proof: serde_json::Value = serde_json::from_str(
            row["metadata"]["annotations"]["cma/native-runtime-upgrade"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(proof["version"], 3);
        assert_eq!(
            proof["retained_policy"]["operation_id"],
            admission.operation_id
        );
        assert_eq!(proof["retained_policy"]["journal_recovery"], true);
        assert_eq!(
            proof["retained_policy"]["predecessor_resource_version"],
            observed.resource_version
        );
        row["metadata"]["resourceVersion"] = json!("42");
        state.calls.clear();
    }
    dispatch(&fixture, &admission).await.unwrap();
    fixture.no_writes();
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
    const POD: &str = "/api/v1/namespaces/cma-test/pods/warm-pod";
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
                "name":"warm-pod","namespace":"cma-test","uid":"pod-uid",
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
async fn retained_policy_observation_refuses_a_concurrent_member_edit() {
    use super::super::read_fixture::Effects;

    let fixture = Resume::new().await;
    let gate = Gate::new();
    let effects = Effects::new(
        &fixture.fixture,
        BTreeMap::from([(PODS.into(), gate.clone())]),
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
async fn retained_policy_observation_rejects_an_incomplete_pod_inventory() {
    let fixture = Resume::new().await;
    let (_, adapter) = fixture.reads(
        BTreeMap::from([(
            PODS.into(),
            (
                200,
                json!({"apiVersion":"v1","kind":"PodList","metadata":{
                    "resourceVersion":"5","continue":"repeated-page"
                },"items":[]}),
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

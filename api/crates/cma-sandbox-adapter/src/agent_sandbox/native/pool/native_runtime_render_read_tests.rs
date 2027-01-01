//! Runtime rendering overlaps reads without changing the live transition proof.
use super::*;
use crate::agent_sandbox::native::pool::{
    fixture::prefix,
    read_fixture::{failure, Gate, Reads},
    runtime_tests::request,
};
use crate::AdapterError;
use std::{collections::BTreeMap, time::Duration};

#[tokio::test]
async fn native_runtime_render_reads_overlap_and_reacquire_all_authority() {
    let fixture = Fixture::new().await;
    let claim = assigned_spec(&fixture, &spec()).await;
    let home = adopted(&fixture, &claim).await;
    let origin = home.receipt.native_authority.as_deref().unwrap();
    let request = request(&home, 1);
    let expected = fixture
        .client
        .runtime_desired(origin, &request, "warm-member")
        .await
        .unwrap();
    let paths = [
        format!("{}/sandboxclaims/{}", prefix(), claim.name),
        VOLUME.into(),
        MEMBER.into(),
    ];
    for _ in 0..2 {
        let gates: BTreeMap<_, _> = paths.iter().map(|p| (p.clone(), Gate::new())).collect();
        let reads = Reads::new(&fixture, BTreeMap::new(), gates.clone());
        let pools = reads.pools(&fixture);
        let origin = origin.clone();
        let request = request.clone();
        let task = tokio::spawn(async move {
            pools
                .runtime_desired(&origin, &request, "warm-member")
                .await
        });
        for gate in gates.values() {
            gate.wait().await;
        }
        assert_eq!(reads.calls.lock().unwrap().len(), 3);
        assert!(!task.is_finished());
        // A faster member/PVC cannot complete rendering before Claim authority.
        gates[MEMBER].respond();
        gates[VOLUME].respond();
        assert!(!task.is_finished());
        gates[&paths[0]].respond();
        let rendered = tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(rendered, expected);
        assert_eq!(reads.calls.lock().unwrap().len(), 3);
    }
}

#[tokio::test]
async fn native_runtime_render_preserves_claim_then_volume_then_member_error_order() {
    let fixture = Fixture::new().await;
    let claim = assigned_spec(&fixture, &spec()).await;
    let home = adopted(&fixture, &claim).await;
    let origin = home.receipt.native_authority.as_deref().unwrap();
    let request = request(&home, 1);
    let claim_path = format!("{}/sandboxclaims/{}", prefix(), claim.name);
    for (first, later) in [
        (claim_path.as_str(), VOLUME),
        (VOLUME, MEMBER),
        (MEMBER, MEMBER),
    ] {
        let gate = Gate::new();
        let mut overrides = BTreeMap::from([(later.into(), failure(403))]);
        overrides.insert(first.into(), failure(429));
        let reads = Reads::new(
            &fixture,
            overrides,
            BTreeMap::from([(first.into(), gate.clone())]),
        );
        let pools = reads.pools(&fixture);
        let origin = origin.clone();
        let request = request.clone();
        let task = tokio::spawn(async move {
            pools
                .runtime_desired(&origin, &request, "warm-member")
                .await
        });
        gate.wait().await;
        assert!(!task.is_finished(), "earlier authority remains pending");
        gate.respond();
        assert!(matches!(
            tokio::time::timeout(Duration::from_secs(2), task)
                .await
                .unwrap()
                .unwrap(),
            Err(AdapterError::AtCapacity(_))
        ));
        assert_eq!(reads.calls.lock().unwrap().len(), 3);
    }
}

#[tokio::test]
async fn native_runtime_render_refuses_replaced_authority_before_later_api_errors() {
    let fixture = Fixture::new().await;
    let claim = assigned_spec(&fixture, &spec()).await;
    let home = adopted(&fixture, &claim).await;
    let origin = home.receipt.native_authority.as_deref().unwrap();
    let request = request(&home, 1);
    let claim_path = format!("{}/sandboxclaims/{}", prefix(), claim.name);
    for (path, pointer, later) in [
        (claim_path.as_str(), "/metadata/uid", Some(VOLUME)),
        (claim_path.as_str(), "/status/sandbox/name", Some(VOLUME)),
        (VOLUME, "/metadata/uid", Some(MEMBER)),
        (VOLUME, "/metadata/ownerReferences/0/uid", Some(MEMBER)),
        (MEMBER, "/metadata/uid", None),
        (MEMBER, "/metadata/ownerReferences/0/uid", None),
    ] {
        let mut replacement = fixture.state.lock().unwrap().rows[path].clone();
        *replacement.pointer_mut(pointer).unwrap() = json!("replacement");
        let mut overrides = BTreeMap::from([(path.into(), (200, replacement))]);
        if let Some(later) = later {
            overrides.insert(later.into(), failure(429));
        }
        let reads = Reads::new(&fixture, overrides, BTreeMap::new());
        assert!(
            matches!(
                reads
                    .pools(&fixture)
                    .runtime_desired(origin, &request, "warm-member")
                    .await,
                Err(AdapterError::Rejected(_))
            ),
            "{path} {pointer}"
        );
        assert_eq!(reads.calls.lock().unwrap().len(), 3);
    }
}

#[tokio::test]
async fn native_runtime_render_classifies_member_image_drift_after_authority_reads() {
    let fixture = Fixture::new().await;
    let claim = assigned_spec(&fixture, &spec()).await;
    let home = adopted(&fixture, &claim).await;
    let origin = home.receipt.native_authority.as_deref().unwrap();
    let request = request(&home, 1);
    let mut member = fixture.state.lock().unwrap().rows[MEMBER].clone();
    member["spec"]["podTemplate"]["spec"]["containers"][0]["image"] =
        json!("example.invalid/runtime:drifted");
    let reads = Reads::new(
        &fixture,
        BTreeMap::from([(MEMBER.into(), (200, member))]),
        BTreeMap::new(),
    );
    assert!(matches!(
        reads
            .pools(&fixture)
            .runtime_desired(origin, &request, "warm-member")
            .await,
        Err(AdapterError::AdmittedSandboxSpecDrift)
    ));
    assert_eq!(reads.calls.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn native_runtime_render_rejects_invalid_local_origin_before_resource_reads() {
    let fixture = Fixture::new().await;
    let claim = assigned_spec(&fixture, &spec()).await;
    let home = adopted(&fixture, &claim).await;
    let request = request(&home, 1);
    for change in ["scope", "claim", "name"] {
        let mut origin = home.receipt.native_authority.as_deref().unwrap().clone();
        let name = if change == "name" {
            "foreign"
        } else {
            "warm-member"
        };
        match change {
            "scope" => origin.claim.request.pool.config_sha256 = "0".repeat(64),
            "claim" => origin.claim.name = "foreign".into(),
            "name" => {}
            _ => unreachable!(),
        }
        let reads = Reads::new(&fixture, BTreeMap::new(), BTreeMap::new());
        assert!(reads
            .pools(&fixture)
            .runtime_desired(&origin, &request, name)
            .await
            .is_err());
        assert!(reads.calls.lock().unwrap().is_empty(), "{change}");
    }
}

#[tokio::test]
async fn native_runtime_render_refuses_changed_mounts_even_with_a_current_digest() {
    let fixture = Fixture::new().await;
    let claim = assigned_spec(&fixture, &spec()).await;
    let home = adopted(&fixture, &claim).await;
    let origin = home.receipt.native_authority.as_deref().unwrap();
    let original = request(&home, 1);
    fixture
        .client
        .validate_runtime_home_request(origin, &home, &original)
        .unwrap();

    for change in ["missing", "swapped", "claim", "read only", "subpath"] {
        let mut changed = original.clone();
        match change {
            "missing" => {
                changed.volumes.pop();
            }
            "swapped" => changed.volumes.swap(1, 2),
            "claim" => changed.volumes[1].pvc.claim_name = "different-claim".into(),
            "read only" => changed.volumes[1].read_only = true,
            "subpath" => changed.volumes[1].sub_path = None,
            _ => unreachable!(),
        }
        changed.metadata.remove("cma/spec-sha256");
        let fingerprint = crate::hosted::provider_request_fingerprint(&changed).unwrap();
        changed
            .metadata
            .insert("cma/spec-sha256".into(), fingerprint);
        assert!(
            matches!(
                fixture.client.validate_runtime_home_request(origin, &home, &changed),
                Err(AdapterError::Rejected(message))
                    if message == "native runtime mounts differ from its original pool home"
            ),
            "{change}",
        );
    }
}

#[cfg(feature = "test-support")]
#[tokio::test]
async fn native_runtime_render_fixture_preserves_the_original_ownership_graph() {
    let fixture = Fixture::new().await;
    let spec = spec();
    let original = assigned_spec(&fixture, &spec).await;
    let home = fixture
        .client
        .fixture_native_home(original.request.home, &spec)
        .unwrap();
    let request = crate::agent_sandbox::native::pool::runtime_tests::request_with_spec(&home, 1, &spec);
    let (claim, member, pvc) = fixture
        .client
        .fixture_native_runtime_objects(&home, &request)
        .unwrap();
    let origin = home.receipt.native_authority.as_deref().unwrap();

    assert_eq!(claim["metadata"]["name"], origin.claim.name);
    assert_eq!(claim["metadata"]["uid"], "claim-uid");
    assert_eq!(claim["metadata"]["resourceVersion"], "1");
    assert_eq!(claim["status"]["sandbox"]["name"], "member");
    assert_eq!(
        claim["metadata"]["annotations"][NATIVE_HOME_ANNOTATION],
        serde_json::to_string(origin).unwrap(),
    );
    assert_eq!(member["metadata"]["uid"], "sandbox-uid");
    assert_eq!(member["metadata"]["resourceVersion"], "7");
    assert_eq!(
        member["metadata"]["ownerReferences"][0]["name"],
        origin.claim.name
    );
    assert_eq!(member["metadata"]["ownerReferences"][0]["uid"], "claim-uid");
    assert_eq!(member["status"]["conditions"][0]["observedGeneration"], 1);
    assert_eq!(pvc["metadata"]["name"], "home-member");
    assert_eq!(pvc["metadata"]["uid"], "pvc-uid");
    assert_eq!(pvc["metadata"]["resourceVersion"], "9");
    assert_eq!(pvc["metadata"]["ownerReferences"][0]["name"], "member");
    assert_eq!(pvc["metadata"]["ownerReferences"][0]["uid"], "sandbox-uid");
    assert_eq!(
        pvc["metadata"]["annotations"]["cma/home-layout"],
        "native-vct-empty-v1"
    );
    let pvc = serde_json::from_value(pvc).unwrap();
    assert_eq!(
        fixture.client.native_attachment(origin, &pvc).unwrap(),
        home
    );
}

#[tokio::test]
async fn native_runtime_render_refuses_changed_request_identity_and_environment() {
    let fixture = Fixture::new().await;
    let claim = assigned_spec(&fixture, &spec()).await;
    let home = adopted(&fixture, &claim).await;
    let origin = home.receipt.native_authority.as_deref().unwrap();
    let original = request(&home, 1);
    fixture
        .client
        .validate_runtime_home_request(origin, &home, &original)
        .unwrap();

    for field in [
        "cma/control-plane",
        "cma/home-identity",
        "cma/native-unknown",
        "cma/agent-sandbox-spec",
        "extra command argument",
        "timeout",
        "extra resource",
        "CHRONO_RUNTIME_CONTROL_TOKEN",
        "CHRONO_RUNTIME_CONTRACT",
        "CHRONO_SANDBOX_ID",
        "CHRONO_RUNTIME_GENERATION",
        "CHRONO_RUNTIME_HOME_IDENTITY",
        "CHRONO_RUNTIME_HOME",
        "HOME",
    ] {
        let mut candidate = original.clone();
        match field {
            field if field.starts_with("cma/") => {
                candidate.metadata.insert(field.into(), "changed".into());
            }
            "extra command argument" => candidate.entrypoint.push("changed".into()),
            "timeout" => candidate.timeout = Some(0),
            "extra resource" => {
                candidate.resource_limits.insert("other".into(), "1".into());
            }
            field => {
                candidate.env.insert(field.into(), "changed".into());
            }
        }
        candidate.metadata.remove("cma/spec-sha256");
        let fingerprint = crate::hosted::provider_request_fingerprint(&candidate).unwrap();
        candidate
            .metadata
            .insert("cma/spec-sha256".into(), fingerprint);
        assert!(
            matches!(
                fixture.client.validate_runtime_home_request(origin, &home, &candidate),
                Err(AdapterError::Rejected(message))
                    if message == "runtime request differs from its admitted native pool/home"
            ),
            "{field}"
        );
    }

    let mut home_with_invalid_receipt = home.clone();
    home_with_invalid_receipt.receipt.storage_generation = "changed".into();
    assert!(matches!(
        fixture.client.validate_runtime_home_request(origin, &home_with_invalid_receipt, &original),
        Err(AdapterError::Rejected(message)) if message == "native home authority does not match its allocation"
    ));
    let mut stale_fingerprint = original;
    stale_fingerprint
        .env
        .insert("OTHER".into(), "changed".into());
    assert!(matches!(
        fixture.client.validate_runtime_home_request(origin, &home_with_invalid_receipt, &stale_fingerprint),
        Err(AdapterError::Rejected(message))
            if message == "runtime request differs from its admitted native pool/home"
    ));
}

#[tokio::test]
async fn native_runtime_render_legacy_observes_claim_before_storage() {
    let fixture = Fixture::new().await;
    let legacy_spec = crate::agent_sandbox::native::pool::tests::spec();
    let claim = assigned_spec(&fixture, &legacy_spec).await;
    let home = adopted(&fixture, &claim).await;
    let claim_row = fixture.row("sandboxclaims", &claim.name);
    let origin: NativePoolHomeOrigin = serde_json::from_str(
        claim_row["metadata"]["annotations"][NATIVE_HOME_ANNOTATION]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let request = request(&home, 1);
    let claim_path = format!("{}/sandboxclaims/{}", prefix(), claim.name);

    let claim_failure = Reads::new(
        &fixture,
        BTreeMap::from([(claim_path.clone(), failure(429))]),
        BTreeMap::new(),
    );
    assert!(matches!(
        claim_failure
            .pools(&fixture)
            .runtime_desired_with_member(&origin, &request, "warm-member")
            .await,
        Err(AdapterError::AtCapacity(_)),
    ));
    assert_eq!(
        claim_failure.calls.lock().unwrap().as_slice(),
        [claim_path.as_str()],
    );

    let ready = Reads::new(&fixture, BTreeMap::new(), BTreeMap::new());
    let (desired, observed_member) = ready
        .pools(&fixture)
        .runtime_desired_with_member(&origin, &request, "warm-member")
        .await
        .unwrap();
    assert!(observed_member.is_none());
    assert_eq!(desired.name_any(), "warm-member");
    assert_eq!(
        ready.calls.lock().unwrap().as_slice(),
        [claim_path.as_str(), VOLUME]
    );
}

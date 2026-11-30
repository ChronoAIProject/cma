use super::{
    fixture::{prefix, Fixture},
    home_tests::{adopted, assigned_spec, MEMBER, VOLUME},
    tests::spec,
    *,
};
use crate::{AdapterError, HomeVolumeMode};
use serde_json::json;
use std::collections::BTreeSet;

fn zero(fixture: &Fixture, binding: &NativePoolBinding) {
    fixture.edit("sandboxwarmpools", &binding.name, |pool| {
        pool["spec"]["replicas"] = json!(0);
        pool["status"] = json!({
            "observedGeneration": pool["metadata"]["generation"],
            "readyReplicas": 0
        });
    });
    fixture.state.lock().unwrap().calls.clear();
}

fn no_writes(fixture: &Fixture) {
    assert!(fixture
        .state
        .lock()
        .unwrap()
        .calls
        .iter()
        .all(|(call, _)| call.starts_with("GET ")));
}

#[tokio::test]
async fn zero_spares_ignores_retained_spec_drift_and_defers_exact_termination() {
    let fixture = Fixture::new().await;
    let mut plan = spec();
    plan.home.mode = HomeVolumeMode::NativeVctEmptyV1;
    plan.home.template_name.clear();
    plan.home.template_generation.clear();
    let claim = assigned_spec(&fixture, &plan).await;
    let home = adopted(&fixture, &claim).await;
    let binding = &claim.request.pool;
    fixture.client.begin_retirement(binding).await.unwrap();
    zero(&fixture, binding);
    {
        let mut state = fixture.state.lock().unwrap();
        let member = state.rows.get_mut(MEMBER).unwrap();
        member["spec"]["podTemplate"]["spec"]["containers"][0]["image"] = json!("new-image");
        member["spec"]["podTemplate"]["metadata"]["labels"]
            .as_object_mut()
            .unwrap()
            .remove("agents.x-k8s.io/claim-uid");
    }
    // A historical definition may have drifted after the pool stopped admitting.
    fixture.edit("sandboxtemplates", &binding.template_name, |template| {
        template["spec"]["podTemplate"]["spec"]["containers"][0]["image"] = json!("new-image");
    });
    let observe = || {
        fixture
            .client
            .request_spare_drain(binding, std::slice::from_ref(&home), &[])
    };
    assert_eq!(observe().await.unwrap(), NativePoolDrainStatus::Confirmed);
    fixture.edit("sandboxclaims", &claim.name, |observed| {
        observed["metadata"]["deletionTimestamp"] = json!("2026-01-01T00:00:00Z");
    });
    assert_eq!(observe().await.unwrap(), NativePoolDrainStatus::Pending);
    fixture.edit("sandboxclaims", &claim.name, |observed| {
        observed["metadata"]
            .as_object_mut()
            .unwrap()
            .remove("deletionTimestamp");
        observed["metadata"]["uid"] = json!("replaced-claim");
    });
    assert!(observe().await.is_err());
    fixture.edit("sandboxclaims", &claim.name, |observed| {
        observed["metadata"]["uid"] = json!(claim.uid);
    });
    {
        let mut state = fixture.state.lock().unwrap();
        let member = state.rows.get_mut(MEMBER).unwrap();
        member["metadata"]["deletionTimestamp"] = json!("2026-01-01T00:00:00Z");
    }
    assert_eq!(observe().await.unwrap(), NativePoolDrainStatus::Pending);
    no_writes(&fixture);
}

#[tokio::test]
async fn zero_spares_requires_terminal_absence_and_scopes_unrecorded_claims() {
    let fixture = Fixture::new().await;
    let claim = assigned_spec(&fixture, &spec()).await;
    let binding = &claim.request.pool;
    fixture.client.begin_retirement(binding).await.unwrap();
    zero(&fixture, binding);
    let claim_path = format!("{}/sandboxclaims/{}", prefix(), claim.name);
    let other_path = format!("{}/sandboxclaims/unrelated", prefix());
    {
        let mut state = fixture.state.lock().unwrap();
        let mut other = state.rows.remove(&claim_path).unwrap();
        other["metadata"]["name"] = json!("unrelated");
        other["metadata"]["uid"] = json!("unrelated-uid");
        other["metadata"]["annotations"]["cma/pool-claim-request"] = json!("unreadable");
        other["spec"]["warmPoolRef"]["name"] = json!("another-pool");
        state.rows.insert(other_path.clone(), other);
        state.rows.remove(MEMBER);
        state.rows.remove(VOLUME);
    }
    let no_terminal = BTreeSet::new();
    let terminal = BTreeSet::from([claim.uid.clone()]);
    let observe = |terminal| {
        fixture.client.request_spare_drain_with_evidence(
            binding,
            &[],
            std::slice::from_ref(&claim),
            terminal,
        )
    };
    assert_eq!(
        observe(&no_terminal).await.unwrap(),
        NativePoolDrainStatus::Pending
    );
    assert_eq!(
        observe(&terminal).await.unwrap(),
        NativePoolDrainStatus::Confirmed
    );
    fixture.edit("sandboxclaims", "unrelated", |other| {
        other["spec"]["warmPoolRef"]["name"] = json!(binding.name);
    });
    assert_eq!(
        observe(&terminal).await.unwrap_err(),
        AdapterError::NativePoolDrainUnrecordedClaim
    );
    no_writes(&fixture);
}

#[tokio::test]
async fn changed_pool_resource_version_defers_zero_spare_confirmation() {
    let fixture = Fixture::new().await;
    let binding = fixture.client.configure(&spec(), 0).await.unwrap().binding;
    fixture.client.begin_retirement(&binding).await.unwrap();
    zero(&fixture, &binding);
    let path = format!("{}/sandboxwarmpools/{}", prefix(), binding.name);
    let gate = fixture.gate(
        format!("GET {}/sandboxclaims", prefix()),
        Some(format!("GET {path}")),
    );
    let observe = fixture.client.request_spare_drain(&binding, &[], &[]);
    let update = async {
        gate.entered.notified().await;
        fixture.edit("sandboxwarmpools", &binding.name, |pool| {
            pool["metadata"]["resourceVersion"] = json!("999");
        });
        gate.release.notify_one();
    };
    let (result, ()) = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        tokio::join!(observe, update)
    })
    .await
    .unwrap();
    assert_eq!(result.unwrap(), NativePoolDrainStatus::Pending);
    no_writes(&fixture);
}

#[tokio::test]
async fn zero_spares_confirms_legacy_home_but_defers_partial_absence() {
    let fixture = Fixture::new().await;
    let claim = assigned_spec(&fixture, &spec()).await;
    let home = adopted(&fixture, &claim).await;
    assert!(!home.request.policy.is_native_vct());
    let binding = &claim.request.pool;
    fixture.client.begin_retirement(binding).await.unwrap();
    zero(&fixture, binding);
    let observe = || {
        fixture
            .client
            .request_spare_drain(binding, std::slice::from_ref(&home), &[])
    };
    assert_eq!(observe().await.unwrap(), NativePoolDrainStatus::Confirmed);
    let volume = fixture.state.lock().unwrap().rows.remove(VOLUME).unwrap();
    assert_eq!(observe().await.unwrap(), NativePoolDrainStatus::Pending);
    {
        let mut state = fixture.state.lock().unwrap();
        state.rows.insert(VOLUME.into(), volume);
        state.rows.get_mut(MEMBER).unwrap()["metadata"]["labels"]
            ["agents.x-k8s.io/warm-pool-sandbox"] = json!(binding.name);
    }
    assert_eq!(
        observe().await.unwrap_err(),
        AdapterError::NativePoolDrainAttachedMember,
    );
    no_writes(&fixture);
}

#[tokio::test]
async fn drain_requires_exact_named_pool_absence() {
    let fixture = Fixture::new().await;
    let binding = fixture.client.configure(&spec(), 0).await.unwrap().binding;
    fixture.client.begin_retirement(&binding).await.unwrap();
    zero(&fixture, &binding);
    let path = format!("{}/sandboxwarmpools/{}", prefix(), binding.name);
    let ambiguous = json!({
        "apiVersion":"v1","kind":"Status","status":"Failure",
        "reason":"NotFound","message":"route not found","code":404,
    });
    let pool = fixture.row("sandboxwarmpools", &binding.name);
    fixture.state.lock().unwrap().read_replies.extend([
        (path.clone(), 200, pool),
        (path.clone(), 404, ambiguous.clone()),
    ]);
    assert!(fixture
        .client
        .request_spare_drain(&binding, &[], &[])
        .await
        .is_err());
    {
        let mut state = fixture.state.lock().unwrap();
        assert!(state.rows.contains_key(&path));
        assert!(state
            .calls
            .iter()
            .any(|(call, _)| call == &format!("GET {}/sandboxwarmpools", prefix())));
        state.read_replies.push_back((path.clone(), 404, ambiguous));
    }
    assert!(fixture
        .client
        .request_spare_drain(&binding, &[], &[])
        .await
        .is_err());
    fixture.state.lock().unwrap().rows.remove(&path);
    assert_eq!(
        fixture
            .client
            .request_spare_drain(&binding, &[], &[])
            .await
            .unwrap(),
        NativePoolDrainStatus::Confirmed,
    );
    no_writes(&fixture);
}

#[tokio::test]
async fn zero_spares_requires_valid_durable_template_identity() {
    let fixture = Fixture::new().await;
    let binding = fixture.client.configure(&spec(), 0).await.unwrap().binding;
    fixture.client.begin_retirement(&binding).await.unwrap();
    zero(&fixture, &binding);
    for wrong in [
        NativePoolBinding {
            template_name: "wrong-template".into(),
            ..binding.clone()
        },
        NativePoolBinding {
            template_uid: String::new(),
            ..binding.clone()
        },
    ] {
        assert!(fixture
            .client
            .request_spare_drain(&wrong, &[], &[])
            .await
            .is_err());
    }
    no_writes(&fixture);
}

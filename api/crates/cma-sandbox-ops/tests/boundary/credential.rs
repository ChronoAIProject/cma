use cma_sandbox_ops::credential_material_rules::{
    CredentialAuthorityIdentity, CredentialSourceIdentity,
};
use cma_sandbox_ops::worker::credential_rotation::{
    active_rotation_request, credential_delivery_projection, credential_maintenance_plan,
    matches_displaced_credential, retained_pending_requires_replacement,
};
use cma_sandbox_ops::worker::credential_rules::*;
use layer2_core::sandbox::store::SandboxStoreError;
use layer3_adapter::wire::v4::{CredentialPlan, RuntimeIdentity};
use layer3_adapter::RuntimeCredential;

#[test]
fn pending_replacement_rule() {
    let pending = CredentialAuthorityIdentity {
        generation: 7,
        provider_key_id: "new",
        provider_state_version: 3,
        issued_at: "issued",
        expires_at: "expiry",
        grant_fingerprint: "grant",
    };
    let route = |lease, source, generation, pending, previous| {
        pending_replacement(lease, source, generation, pending, previous)
    };
    assert_eq!(
        route(
            None,
            CredentialSourceIdentity::Managed,
            7,
            Some(pending),
            Some("old")
        ),
        Some("grant")
    );
    assert_eq!(
        route(
            None,
            CredentialSourceIdentity::Managed,
            7,
            Some(pending),
            Some("new")
        ),
        None
    );
    assert_eq!(
        route(
            Some(&8u64),
            CredentialSourceIdentity::Managed,
            7,
            Some(pending),
            Some("old")
        ),
        None
    );
    assert_eq!(
        route(
            None,
            CredentialSourceIdentity::Provided { digest: "hash" },
            7,
            Some(pending),
            Some("old")
        ),
        None
    );
    assert_eq!(
        route(
            None,
            CredentialSourceIdentity::Managed,
            8,
            Some(pending),
            Some("old")
        ),
        None
    );
    assert_eq!(
        route(
            None,
            CredentialSourceIdentity::Managed,
            7,
            None,
            Some("old")
        ),
        None
    );
}

#[test]
fn credential_delivery_rule() {
    let (mut sandbox, _) = super::runtime_authority_fixture();
    let previous = sandbox.credential.current.clone().unwrap();
    let mut pending = previous.clone();
    pending.generation = 2;
    pending.provider_key_id = "provider-key-next".into();
    pending.grant_fingerprint =
        layer2_core::profiles::content_digest(&sandbox.credential.effective_reaches()).unwrap();
    sandbox.credential.key_generation = 2;
    sandbox.credential.pending = Some(pending.clone());
    assert!(!retained_pending_requires_replacement(&sandbox).unwrap());
    assert!(
        credential_delivery_projection(&sandbox, &previous, sandbox.updated_at.clone())
            .unwrap()
            .is_none()
    );
    assert!(
        credential_delivery_projection(&sandbox, &pending, "2026-09-04T00:00:00Z".into())
            .unwrap()
            .is_none()
    );

    let mut wrong_version = pending.clone();
    wrong_version.provider_state_version += 1;
    assert!(
        credential_delivery_projection(&sandbox, &wrong_version, sandbox.updated_at.clone())
            .unwrap()
            .is_none()
    );
    let mut wrong_expiry = pending.clone();
    wrong_expiry.expires_at.push('1');
    assert!(
        credential_delivery_projection(&sandbox, &wrong_expiry, sandbox.updated_at.clone())
            .unwrap()
            .is_none()
    );
    let same_timestamp =
        credential_delivery_projection(&sandbox, &pending, sandbox.updated_at.clone())
            .unwrap()
            .unwrap();
    assert_eq!(same_timestamp.updated_at, sandbox.updated_at);

    let projected =
        credential_delivery_projection(&sandbox, &pending, "2026-09-05T00:00:01Z".into())
            .unwrap()
            .unwrap();
    assert_eq!(projected.credential.current, Some(pending));
    assert!(projected.credential.pending.is_none());
    assert!(projected.credential.delivered);
    assert_eq!(
        projected.credential.revoke_debt[0].provider_key_id,
        "provider-key"
    );
    assert_eq!(
        projected.credential.revoke_debt[0].queued_at,
        "2026-09-05T00:00:01Z"
    );
    assert_eq!(projected.updated_at, "2026-09-05T00:00:01Z");
    assert_eq!(projected.revision, 8);
    assert_eq!(projected.runtime, sandbox.runtime);
    assert_eq!(projected.lifecycle.home, sandbox.lifecycle.home);

    let stale = sandbox.credential.pending.as_mut().unwrap();
    stale.grant_fingerprint = "0".repeat(64);
    assert!(retained_pending_requires_replacement(&sandbox).unwrap());
    assert!(credential_delivery_projection(
        &sandbox,
        sandbox.credential.pending.as_ref().unwrap(),
        sandbox.updated_at.clone(),
    )
    .unwrap()
    .is_none());

    let (mut supplied, _) = super::runtime_authority_fixture();
    supplied.credential.source = layer2_core::sandbox::SandboxCredentialSource::Binding {
        binding_id: "binding".into(),
        tool_endpoint: None,
    };
    let previous = supplied.credential.current.as_mut().unwrap();
    previous.provider_key_id = format!("provided-{}", "a".repeat(64));
    previous.expires_at.clear();
    let mut pending = previous.clone();
    pending.generation = 2;
    pending.provider_key_id = format!("provided-{}", "b".repeat(64));
    pending.grant_fingerprint =
        layer2_core::profiles::content_digest(&supplied.credential.effective_reaches()).unwrap();
    supplied.credential.key_generation = 2;
    supplied.credential.pending = Some(pending.clone());
    supplied
        .credential
        .queue_revoke("unrelated".into(), supplied.updated_at.clone());
    let published =
        credential_delivery_projection(&supplied, &pending, supplied.updated_at.clone())
            .unwrap()
            .unwrap();
    assert_eq!(published.credential.current, Some(pending));
    assert_eq!(published.credential.revoke_debt.len(), 1);
    assert_eq!(
        published.credential.revoke_debt[0].provider_key_id,
        "unrelated"
    );

    assert!(matches!(
        credential_publication(CredentialSourceIdentity::Provided { digest: "hash" }, None),
        CredentialPublication::MissingPrevious
    ));
}

#[test]
fn credential_scope_rule() {
    assert!(credential_scope("current", "current"));
    assert!(!credential_scope("old", "current"));
}

#[test]
fn rotation_generation_rule() {
    let runtime = RuntimeIdentity {
        sandbox_id: "sandbox".into(),
        generation: 2,
        home_identity: "home".into(),
        boot_id: "a".repeat(32),
    };
    let plan = CredentialPlan {
        value: RuntimeCredential::new("fixture-credential"),
        custody_generation: Some(7),
        github_route: None,
    };
    assert!(matches!(
        active_rotation_request("sandbox", 0, runtime.clone(), plan.clone()),
        Err(SandboxStoreError::Conflict)
    ));
    let request = active_rotation_request("sandbox", 7, runtime.clone(), plan.clone()).unwrap();
    assert_eq!(request.authority_fence, 7);
    assert_eq!(request.request.credential, plan);
    let origin = request.provenance.as_ref().unwrap();
    assert_eq!(origin.originating_fence, 7);
    assert_eq!(origin.runtime, runtime);
    assert_eq!(origin.workspace_id, None);
}

#[test]
fn credential_revision_rule() {
    assert_eq!(credential_revision(7), Some(8));
    assert_eq!(credential_revision(u64::MAX - 1), Some(u64::MAX));
    assert_eq!(credential_revision(u64::MAX), None);
}

#[test]
fn managed_delivery_valid_rule() {
    use cma_sandbox_ops::worker::credential_policy::credential_valid_for_delivery;
    use std::time::{Duration, SystemTime};
    let (mut sandbox, _) = super::runtime_authority_fixture();
    let mut pending = sandbox.credential.current.clone().unwrap();
    pending.expires_at = "2026-09-05T00:05:00Z".into();
    sandbox.credential.pending = Some(pending);
    let now = SystemTime::UNIX_EPOCH
        + Duration::from_secs(layer2_core::seconds_from_rfc3339("2026-09-05T00:00:00Z").unwrap());
    assert!(!credential_valid_for_delivery(&sandbox, now));
    assert!(credential_valid_for_delivery(
        &sandbox,
        now - Duration::from_secs(1)
    ));
    assert!(!managed_delivery_valid(u64::MAX, Some(u64::MAX), 300));
    assert!(!managed_delivery_valid(0, None, 300));
}

#[test]
fn credential_rotation_due_rule() {
    use cma_sandbox_ops::worker::credential_policy::credential_rotation_at;
    use std::time::{Duration, SystemTime};
    let (mut sandbox, _) = super::runtime_authority_fixture();
    let issued = SystemTime::UNIX_EPOCH
        + Duration::from_secs(layer2_core::seconds_from_rfc3339("2026-09-05T00:00:00Z").unwrap());
    assert_eq!(
        credential_rotation_at(&sandbox),
        Some(issued + Duration::from_secs(43_200))
    );
    sandbox.credential.current.as_mut().unwrap().expires_at = "2026-09-05T00:06:00Z".into();
    assert_eq!(
        credential_rotation_at(&sandbox),
        Some(issued + Duration::from_secs(60))
    );
    assert_eq!(credential_rotation_due(u64::MAX, 10, 1, 0), None);
    assert_eq!(credential_rotation_due(0, 299, 10, 300), None);
}

#[test]
fn credential_rotation_receiver_rule() {
    let stored = (Some(8), Some("current-boot"));
    assert!(credential_rotation_receiver(
        "sandbox",
        stored,
        ("sandbox", 8, "current-boot")
    ));
    for foreign in [
        ("another-sandbox", 8, "current-boot"),
        ("sandbox", 7, "current-boot"),
        ("sandbox", 8, "old-boot"),
    ] {
        assert!(!credential_rotation_receiver("sandbox", stored, foreign));
    }
    assert!(!credential_rotation_receiver(
        "sandbox",
        (None, stored.1),
        ("sandbox", 8, "current-boot")
    ));
    assert!(!credential_rotation_receiver(
        "sandbox",
        (stored.0, None),
        ("sandbox", 8, "current-boot")
    ));
}

#[test]
fn credential_rotation_receipt_rule() {
    let sent = (8, "operation");
    assert!(credential_rotation_receipt(sent, sent, true));
    assert!(!credential_rotation_receipt(sent, (7, "operation"), true));
    assert!(!credential_rotation_receipt(sent, (8, "another"), true));
    assert!(!credential_rotation_receipt(sent, sent, false));
}

#[test]
fn displaced_credential_readback_rule() {
    let (sandbox, _) = super::runtime_authority_fixture();
    let displaced = sandbox.credential.current.as_ref().unwrap();
    let record = cma_sandbox_ops::credential_material::CredentialMaterial {
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        source: sandbox.credential.source.clone(),
        authority: displaced.clone(),
        value: cma_auth::SecretValue::new("credential".into()),
        github_route: None,
    };
    assert!(matches_displaced_credential(
        &sandbox,
        displaced,
        Some(&record)
    ));
    assert!(!matches_displaced_credential(&sandbox, displaced, None));

    let mut wrong = record.clone();
    wrong.owner = layer2_core::SubjectId::new("another-owner");
    assert!(!matches_displaced_credential(
        &sandbox,
        displaced,
        Some(&wrong)
    ));
    let mut wrong = record.clone();
    wrong.sandbox_id = layer2_core::SandboxId("another-sandbox".into());
    assert!(!matches_displaced_credential(
        &sandbox,
        displaced,
        Some(&wrong)
    ));
    let mut wrong = record.clone();
    wrong.source = layer2_core::sandbox::SandboxCredentialSource::Provided {
        key_sha256: "hash".into(),
    };
    assert!(!matches_displaced_credential(
        &sandbox,
        displaced,
        Some(&wrong)
    ));
    let mut wrong = record;
    wrong.authority.grant_fingerprint = "other-scope".into();
    assert!(!matches_displaced_credential(
        &sandbox,
        displaced,
        Some(&wrong)
    ));
}

#[test]
fn credential_maintenance_rule() {
    let (mut sandbox, _) = super::runtime_authority_fixture();
    let current = sandbox.credential.current.as_ref().unwrap();
    let mut pending = current.clone();
    pending.generation += 1;
    pending.provider_key_id = "replacement".into();
    sandbox.credential.key_generation = pending.generation;

    sandbox
        .credential
        .queue_revoke("retired-first".into(), sandbox.updated_at.clone());
    sandbox
        .credential
        .queue_revoke("retired-second".into(), sandbox.updated_at.clone());
    let cleanup = credential_maintenance_plan(&sandbox, false);
    assert!(
        matches!(cleanup, CredentialMaintenance::Clean(debt) if debt.provider_key_id == "retired-first")
    );

    sandbox.credential.pending = Some(pending);
    let expected = sandbox.credential.pending.as_ref().unwrap();
    let delivery = credential_maintenance_plan(&sandbox, false);
    assert!(
        matches!(delivery, CredentialMaintenance::Deliver(actual) if std::ptr::eq(expected, actual))
    );
    let replacement = credential_maintenance_plan(&sandbox, true);
    assert!(
        matches!(replacement, CredentialMaintenance::Issue(Some(actual)) if std::ptr::eq(expected, actual))
    );

    sandbox.credential.pending = None;
    sandbox.credential.source = layer2_core::sandbox::SandboxCredentialSource::Provided {
        key_sha256: "fixture".into(),
    };
    assert!(matches!(
        credential_maintenance_plan(&sandbox, false),
        CredentialMaintenance::Idle
    ));
}

#[test]
fn credential_rotation_clock_rule() {
    assert!(credential_rotation_clock(Some((10, 88)), Some((10, 88))));
    assert!(!credential_rotation_clock(Some((10, 88)), Some((10, 87))));
    assert!(credential_rotation_clock(
        Some((10, 999_999_999)),
        Some((11, 0))
    ));
    assert!(!credential_rotation_clock(None, Some((11, 0))));
    assert!(!credential_rotation_clock(Some((0, 0)), None));
}

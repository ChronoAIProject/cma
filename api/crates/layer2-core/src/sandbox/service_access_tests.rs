use crate::profiles::content_digest;
use crate::{ServiceId, SubjectId};

use super::lifecycle_test_support::{checkpoint, sandbox, NOW};
use super::store::{
    SandboxAdmission, SandboxAdmissionName, SandboxAdmissionReplay, SandboxEventStore,
    SandboxStore, SandboxStoreError, SandboxTransaction, SandboxTransactionStore,
};
use super::*;

#[test]
fn recovered_catalog_connection_grants_the_canonical_service() {
    use super::agent_access_catalog::{RequestableCatalog, RequestableService};

    let mut sandbox = paused();
    let scope = [ServiceId::new("formalization")];
    let catalog = RequestableCatalog::new(vec![RequestableService {
        catalog_id: "fixture-catalog".into(),
        slug: scope[0].to_string(),
        name: "Formalization".into(),
        approval_fingerprint: "a".repeat(64),
    }])
    .unwrap()
    .with_owner_connections(
        Default::default(),
        [(
            "fixture-catalog".to_owned(),
            ServiceId::new("fixture-official"),
        )]
        .into(),
    );
    let bindings = catalog.bind_missing(&scope, &[]).unwrap();
    catalog.verify_bindings(&bindings).unwrap();
    assert_eq!(
        catalog.connection_checks(&bindings, &scope),
        Some(vec![ServiceId::new("fixture-official")])
    );
    let grant = sandbox
        .grant_service_access(&sandbox.owner.clone(), &scope, NOW.into())
        .unwrap()
        .unwrap();
    assert_eq!(grant.services, scope);
}

fn paused() -> Sandbox {
    let mut value = sandbox();
    value.status = SandboxStatus::Paused;
    value.runtime = None;
    value.lifecycle.checkpoints.latest = Some(checkpoint(1, NOW));
    value.revision = 1;
    value.credential.reaches = vec![
        ServiceId::new("model-service"),
        ServiceId::new("skills-service"),
    ];
    value.profile.digest = content_digest(&value.profile.content).unwrap();
    value.validate().unwrap();
    value
}

fn grant(value: &mut Sandbox) -> SandboxServiceGrant {
    value
        .grant_service_access(
            &value.owner.clone(),
            &[ServiceId::new("repository-service")],
            NOW.into(),
        )
        .unwrap()
        .unwrap()
}

fn transaction(before: &Sandbox, next: Sandbox, grant: SandboxServiceGrant) -> SandboxTransaction {
    SandboxTransaction::SaveSandboxAndAppend {
        command_revival: None,
        released_runtime: None,
        expected_revision: before.revision,
        sandbox: Box::new(next),
        event_at: NOW.into(),
        event: SandboxEventKind::ServiceAccessGranted { grant },
    }
}

#[test]
fn explicit_service_access_preserves_profile_creation_scope_and_admission_identity() {
    let mut original = paused();
    original.origin = SandboxOrigin::Trigger {
        launch_id: "lch_grant".into(),
    };
    original.status = SandboxStatus::Provisioning;
    let admission = SandboxAdmission::new(
        original.clone(),
        SandboxAdmissionName::Exact(original.name.clone()),
        3,
        NOW.into(),
    )
    .unwrap();
    original.status = SandboxStatus::Paused;
    let mut changed = original.clone();
    let authorization = grant(&mut changed);
    assert_eq!(changed.profile, original.profile);
    assert_eq!(changed.credential.reaches, original.credential.reaches);
    assert_eq!(changed.lifecycle, original.lifecycle);
    assert_eq!(changed.last_activity_at, original.last_activity_at);
    assert_eq!(
        changed.credential.key_generation,
        original.credential.key_generation + 1
    );
    assert_eq!(
        authorization.credential_generation_floor,
        changed.credential.key_generation
    );
    assert!(changed.needs_service_access_credential());
    assert_eq!(
        changed.credential.effective_reaches(),
        ["model-service", "repository-service", "skills-service"].map(ServiceId::new)
    );
    SandboxAdmissionReplay::new(changed, admission.name, admission.admission_fingerprint).unwrap();
}

#[test]
fn service_access_is_sorted_deduplicated_and_replayed_without_mutating_live_state() {
    let mut value = paused();
    let owner = value.owner.clone();
    let added = value
        .grant_service_access(
            &owner,
            &[
                ServiceId::new("z-service"),
                ServiceId::new("repository-service"),
                ServiceId::new("repository-service"),
                ServiceId::new("skills-service"),
            ],
            NOW.into(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        added.services,
        ["repository-service", "z-service"].map(ServiceId::new)
    );
    value.status = SandboxStatus::Active;
    value.runtime = sandbox().runtime;
    let before = value.clone();
    assert_eq!(
        value
            .grant_service_access(&owner, &added.services, NOW.into())
            .unwrap(),
        None
    );
    assert_eq!(value, before);
}

#[test]
fn invalid_or_unsettled_service_access_requests_are_atomic_refusals() {
    for index in 0..13 {
        let mut value = paused();
        let mut owner = value.owner.clone();
        let mut services = vec![ServiceId::new("repository-service")];
        let mut at = NOW.to_owned();
        match index {
            0 => owner = SubjectId::new("other-owner"),
            1 => services.clear(),
            2 => services = vec![ServiceId::new("bad\nservice")],
            3 => services = vec![ServiceId::new(" repository-service")],
            4 => services = vec![ServiceId::new("x".repeat(257))],
            5 => services = vec![ServiceId::new("repository-service"); 33],
            6 => at = "not-a-date".into(),
            7 => at = "2026-09-04T00:00:00Z".into(),
            8 => value.status = SandboxStatus::Active,
            9 => value.status = SandboxStatus::Reviving,
            10 => value.credential.pending = value.credential.current.clone(),
            11 => value.revision = u64::MAX,
            _ => value.credential.key_generation = u64::MAX,
        }
        let before = value.clone();
        assert!(
            value.grant_service_access(&owner, &services, at).is_err(),
            "case {index}"
        );
        assert_eq!(value, before, "case {index}");
    }
}

#[test]
fn service_access_has_a_cumulative_bound_and_rejects_forged_records() {
    let mut value = paused();
    let owner = value.owner.clone();
    value
        .grant_service_access(
            &owner,
            &(0..32)
                .map(|i| ServiceId::new(format!("service-{i:02}")))
                .collect::<Vec<_>>(),
            NOW.into(),
        )
        .unwrap();
    let before = value.clone();
    assert!(value
        .grant_service_access(&owner, &[ServiceId::new("extra")], NOW.into())
        .is_err());
    assert_eq!(value, before);
    for index in 0..8 {
        let mut invalid = value.clone();
        let authorization = &mut invalid.credential.service_grants[0];
        match index {
            0 => authorization.authorized_by = SubjectId::new("other"),
            1 => authorization.authorized_at = "2026-09-04T00:00:00Z".into(),
            2 => authorization.authorized_at = "2026-09-06T00:00:00Z".into(),
            3 => authorization.services.swap(0, 1),
            4 => authorization.services.clear(),
            5 => authorization.services = vec![ServiceId::new("skills-service")],
            6 => authorization.credential_generation_floor = 0,
            _ => authorization.credential_generation_floor += 1,
        }
        assert!(invalid.validate().is_err(), "case {index}");
    }
}

#[test]
fn legacy_serialization_omits_empty_service_access_and_roundtrips_new_grants() {
    let mut value = paused();
    let old = serde_json::to_value(&value).unwrap();
    assert!(old["credential"].get("service_grants").is_none());
    assert_eq!(serde_json::from_value::<Sandbox>(old).unwrap(), value);
    grant(&mut value);
    let decoded: Sandbox = serde_json::from_value(serde_json::to_value(&value).unwrap()).unwrap();
    decoded.validate().unwrap();
    assert_eq!(decoded, value);
}

#[tokio::test]
async fn service_access_store_requires_the_exact_owner_event_and_preserves_replay() {
    let store = InMemorySandboxStore::default();
    let original = paused();
    store.create_sandbox(original.clone()).await.unwrap();
    let mut changed = original.clone();
    let authorization = grant(&mut changed);
    assert_eq!(
        store
            .save_sandbox(original.revision, changed.clone())
            .await
            .unwrap_err(),
        SandboxStoreError::Conflict
    );
    for index in 0..5 {
        let mut invalid = changed.clone();
        let mut event = authorization.clone();
        match index {
            0 => invalid.profile.revision += 1,
            1 => invalid.credential.reaches.push(ServiceId::new("implicit")),
            2 => invalid.name = "unrelated change".into(),
            3 => event.authorized_by = SubjectId::new("other"),
            _ => event.services.push(ServiceId::new("extra")),
        }
        assert_eq!(
            store
                .commit(transaction(&original, invalid, event))
                .await
                .unwrap_err(),
            SandboxStoreError::Conflict
        );
        assert_eq!(
            store.get_sandbox(&original.id).await.unwrap(),
            Some(original.clone())
        );
        assert!(store
            .sandbox_events(&original.id, 0, 10)
            .await
            .unwrap()
            .is_empty());
    }
    store
        .commit(transaction(
            &original,
            changed.clone(),
            authorization.clone(),
        ))
        .await
        .unwrap();
    assert_eq!(
        store.get_sandbox(&original.id).await.unwrap(),
        Some(changed.clone())
    );
    assert_eq!(
        store.sandbox_events(&original.id, 0, 10).await.unwrap()[0].kind,
        SandboxEventKind::ServiceAccessGranted {
            grant: authorization.clone()
        }
    );
    assert_eq!(
        store
            .commit(transaction(&original, changed.clone(), authorization))
            .await
            .unwrap_err(),
        SandboxStoreError::Conflict
    );
    let mut stale = changed.clone();
    stale.credential.key_generation -= 1;
    stale.revision += 1;
    assert_eq!(
        store
            .save_sandbox(changed.revision, stale)
            .await
            .unwrap_err(),
        SandboxStoreError::Conflict
    );
    let mut preloaded = changed;
    preloaded.id = crate::SandboxId("sbx_preloaded".into());
    preloaded.revision = 1;
    assert!(store.create_sandbox(preloaded).await.is_err());
}

#[test]
fn retained_grant_history_keeps_original_membership_and_limits() {
    let mut value = paused();
    let invalid = || SandboxModelError::invalid_value("sandbox.service_access");
    let mut reaches = vec![ServiceId::new("baseline"), ServiceId::new("baseline")];
    value.credential.reaches = reaches.clone();
    value.credential.key_generation = 9;
    let row = |names: &[&str], floor| SandboxServiceGrant {
        services: names.iter().map(|name| ServiceId::new(*name)).collect(),
        authorized_by: value.owner.clone(),
        authorized_at: NOW.into(),
        credential_generation_floor: floor,
    };
    // Old reaches are a membership source even if an earlier stored record
    // repeated them. Legacy additions accept exact trimmed Unicode names.
    let first = row(&["calendar", "é"], 2);
    let second = row(&["mail", "repository"], 3);
    value.credential.service_grants = vec![first.clone(), second.clone()];
    assert_eq!(value.validate_service_access(), Ok(()));
    for names in [
        vec!["baseline"],
        vec!["calendar"],
        vec!["é"],
        vec!["mail", "mail"],
        vec!["repository", "mail"],
        vec![" mail"],
        vec!["mail\0"],
    ] {
        let mut changed = value.clone();
        changed.credential.service_grants[1].services =
            names.iter().map(|name| ServiceId::new(*name)).collect();
        assert_eq!(
            changed.validate_service_access(),
            Err(invalid()),
            "{names:?}"
        );
    }
    let mut changed = value.clone();
    changed.credential.service_grants[1].credential_generation_floor =
        first.credential_generation_floor;
    assert_eq!(changed.validate_service_access(), Err(invalid()));
    changed = value.clone();
    changed.credential.service_grants[1].authorized_at = "malformed".into();
    assert_eq!(changed.validate_service_access(), Err(invalid()));
    changed = value.clone();
    changed.created_at = "malformed".into();
    assert_eq!(changed.validate_service_access(), Err(invalid()));
    changed.credential.service_grants.clear();
    changed.updated_at = "also malformed".into();
    assert_eq!(changed.validate_service_access(), Ok(()));

    // A valid prior grant with exactly 32 additions reaches the cumulative
    // limit; the next distinct name is still refused.
    let mut bounded = value.clone();
    bounded.credential.service_grants[0].services = (0..32)
        .map(|at| ServiceId::new(format!("service-{at:02}")))
        .collect();
    bounded.credential.service_grants.truncate(1);
    assert_eq!(bounded.validate_service_access(), Ok(()));
    bounded.credential.service_grants.push(second);
    assert_eq!(bounded.validate_service_access(), Err(invalid()));

    reaches.push(ServiceId::new("calendar"));
    value.credential.reaches = reaches;
    assert_eq!(value.validate_service_access(), Err(invalid()));
}

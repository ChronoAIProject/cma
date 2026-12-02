use crate::profiles::content_digest;
use crate::{ServiceId, SubjectId};

use super::lifecycle_test_support::{checkpoint, sandbox, NOW};
use super::store::{
    SandboxAdmission, SandboxAdmissionName, SandboxAdmissionReplay, SandboxEventStore,
    SandboxLifecycleAgentScope, SandboxLifecycleExecutionStore, SandboxLifecycleMutation,
    SandboxMutationGuard, SandboxStore, SandboxStoreError, SandboxTransaction,
    SandboxTransactionStore,
};
use super::*;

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
fn revive_replacement_authority_requires_admitted_scope_and_issued_custody() {
    let mut current = paused();
    let old_scope = current.revive_credential_scope_digest().unwrap();
    grant(&mut current);
    super::lifecycle_execution_tests::seed_revive(
        &mut current,
        SandboxReviveCause::ExplicitRequest,
    );
    let admitted_scope = current.revive_credential_scope_digest().unwrap();
    let now_ms = i64::try_from(crate::seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1_000;
    let issued = SandboxCredentialAuthority {
        generation: current.credential.next_generation().unwrap(),
        provider_key_id: "replacement-key".into(),
        provider_state_version: 1,
        issued_at: NOW.into(),
        expires_at: "2026-09-06T00:00:00Z".into(),
        // The issuer authenticates its own fingerprint, including node access.
        grant_fingerprint: "c".repeat(64),
    };
    current
        .validate_replacement_service_access_credential(&issued, &issued, &admitted_scope, now_ms)
        .unwrap();
    let before = current.clone();
    let mut wrong_custody = issued.clone();
    wrong_custody.grant_fingerprint = "d".repeat(64);
    let mut expired = issued.clone();
    expired.expires_at = NOW.into();
    let mut malformed = issued.clone();
    malformed.grant_fingerprint = "invalid".into();
    let mut reused_key = issued.clone();
    reused_key.provider_key_id = current
        .credential
        .current
        .as_ref()
        .unwrap()
        .provider_key_id
        .clone();
    for (candidate, custody, scope) in [
        (&issued, &issued, &old_scope),
        (&wrong_custody, &issued, &admitted_scope),
        (&expired, &expired, &admitted_scope),
        (&malformed, &malformed, &admitted_scope),
        (&reused_key, &reused_key, &admitted_scope),
    ] {
        assert!(current
            .validate_replacement_service_access_credential(candidate, custody, scope, now_ms)
            .is_err());
        assert_eq!(current, before);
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

#[tokio::test]
async fn generic_revive_publication_rejects_credential_replacement_without_delivery() {
    let store = InMemorySandboxStore::default();
    let mut current = paused();
    store.create_sandbox(current.clone()).await.unwrap();
    let before_grant = current.clone();
    let grant = grant(&mut current);
    store
        .commit(transaction(&before_grant, current.clone(), grant))
        .await
        .unwrap();

    let before_revive = current.revision;
    super::lifecycle_execution_tests::seed_revive(
        &mut current,
        SandboxReviveCause::ExplicitRequest,
    );
    store
        .save_sandbox(before_revive, current.clone())
        .await
        .unwrap();
    let lease = current.in_flight_operation().unwrap().clone();
    let before_reservation = current.revision;
    let generation = current
        .reserve_lifecycle_runtime_generation(2, &lease.owner_member, lease.op_fence, NOW.into())
        .unwrap();
    store
        .save_sandbox(before_reservation, current.clone())
        .await
        .unwrap();
    let receiver = RuntimeBinding {
        boot_id: Some("a".repeat(32)),
        provision_generation: Some(generation),
        bound_at: NOW.into(),
        ..current
            .lifecycle
            .suspended_runtime
            .as_deref()
            .unwrap()
            .clone()
    };
    let before_bind = current.revision;
    current
        .bind_lifecycle_runtime(receiver, &lease.owner_member, lease.op_fence, NOW.into())
        .unwrap();
    store
        .save_sandbox(before_bind, current.clone())
        .await
        .unwrap();
    assert!(current.needs_service_access_credential());
    let events = store.sandbox_events(&current.id, 0, 10).await.unwrap();
    let previous = current.credential.current.as_ref().unwrap();
    let key_generation = current.credential.next_generation().unwrap();

    for (fingerprint, expires_at, valid_aggregate) in [
        (
            previous.grant_fingerprint.clone(),
            "2026-09-06T00:00:00Z",
            true,
        ),
        ("c".repeat(64), NOW, true),
        ("invalid".into(), "2026-09-06T00:00:00Z", false),
        ("c".repeat(64), "2026-09-06T00:00:00Z", true),
    ] {
        let mut next = current.clone();
        next.revision += 1;
        next.updated_at = NOW.into();
        next.work.reset_schedule(NOW.into());
        next.credential.key_generation = key_generation;
        next.credential.delivered = true;
        next.credential.current = Some(SandboxCredentialAuthority {
            generation: key_generation,
            provider_key_id: "replacement-key".into(),
            provider_state_version: 1,
            issued_at: NOW.into(),
            expires_at: expires_at.into(),
            grant_fingerprint: fingerprint,
        });
        next.credential
            .queue_revoke(previous.provider_key_id.clone(), NOW.into());
        assert_eq!(next.validate().is_ok(), valid_aggregate);
        let result = store
            .commit_sandbox_lifecycle(SandboxLifecycleMutation {
                guard: SandboxMutationGuard::capture(&current),
                sandbox: next,
                agents: vec![],
                agent_scope: SandboxLifecycleAgentScope::Touched,
                appended_at: NOW.into(),
                events: vec![SandboxEventKind::CredentialChanged { key_generation }],
            })
            .await;
        if valid_aggregate {
            assert_eq!(
                result,
                Err(SandboxStoreError::InvalidTransaction(
                    "sandbox lifecycle mutation is not bounded or ordered",
                ))
            );
        } else {
            assert!(matches!(result, Err(SandboxStoreError::Corrupt(_))));
        }
        assert_eq!(
            store.get_sandbox(&current.id).await.unwrap(),
            Some(current.clone())
        );
        assert_eq!(
            store.sandbox_events(&current.id, 0, 10).await.unwrap(),
            events
        );
    }
}

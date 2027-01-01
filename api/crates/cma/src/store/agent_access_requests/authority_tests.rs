use super::*;
use crate::store::sandbox_mongo::record_bson;
use crate::store::sandboxes::sandbox_replacement_fields;
use cma_core_store::agent_command_store::AgentCommandStore;
use layer2_core::sandbox::agent_io::{
    AgentResponseStatus, CommandFailure, CommandFailureCode, CommandLedgerError,
    CommandReservationResult,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::SandboxStore;
use std::time::Duration;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_revive_notification_reconciles_original_admission_and_releases_scope() {
    for admitted_before_drift in [false, true] {
        let (client, name, store, mut record) = super::super::tests::approved_fixture().await;
        let (_, mut sandbox) = store.verify_access_request_lineage(&record).await.unwrap();
        sandbox.credential.reaches = record.approved_services().unwrap().to_vec();
        let credential = sandbox.credential.current.clone().unwrap();
        let mut revive = ActiveOpLease::successor(
            None,
            "original-revive".into(),
            MajorOpKind::ReviveSandbox,
            "fixture-member".into(),
            now_millis(),
        )
        .unwrap();
        revive.op_fence = 7;
        let mut fields = sandbox_replacement_fields(&sandbox).unwrap();
        fields.insert("op_lease", record_bson(&revive).unwrap());
        store
            .sandboxes
            .update_one(doc! {"_id": sandbox.id.as_str()}, doc! {"$set": fields})
            .await
            .unwrap();
        record.phase = AgentAccessPhase::Reviving;
        record.progress.pause_operation_id = Some("original-pause".into());
        record.progress.revive_operation_id = Some(revive.op_id.clone());
        record.progress.grant_generation_floor = Some(credential.generation - 1);
        store
            .agent_access_requests
            .replace_one(doc! {"_id": &record.id}, document(&record).unwrap())
            .await
            .unwrap();

        let lease = record.lease.as_ref().unwrap();
        let mut progress = record.progress.clone();
        progress.delivered_runtime = sandbox.runtime.clone();
        progress.delivered_credential = Some(credential);
        let notifying = store
            .advance_access_request(
                lease,
                AgentAccessPhase::Reviving,
                AgentAccessPhase::Notifying,
                progress,
            )
            .await
            .unwrap();
        assert_eq!(notifying.progress.sandbox_operation_fence, Some(7));
        assert_eq!(
            store.prepare_access_notification(lease).await.unwrap(),
            notifying
        );
        let reservation = store.notification_reservation_for_test(&notifying).await;
        let original = if admitted_before_drift {
            let CommandReservationResult::Created(command) = store
                .reserve_command_at_sandbox_fence(reservation.clone(), 7)
                .await
                .unwrap()
            else {
                panic!("first Revive notification must be admitted once");
            };
            Some(command)
        } else {
            None
        };
        revive.op_id = "newer-revive".into();
        revive.op_fence = 8;
        store
            .sandboxes
            .update_one(
                doc! {"_id": sandbox.id.as_str()},
                doc! {"$set": {"op_lease": record_bson(&revive).unwrap()}},
            )
            .await
            .unwrap();
        assert_eq!(
            store.reserve_command_at_sandbox_fence(reservation, 7).await,
            original
                .clone()
                .map_or(Err(CommandLedgerError::StaleClaim), |command| Ok(
                    CommandReservationResult::Existing(command)
                ))
        );
        store
            .release_access_request(lease, Duration::ZERO)
            .await
            .unwrap();
        let next = store
            .claim_access_request("notification-retry")
            .await
            .unwrap()
            .unwrap();
        let next_lease = next.lease.as_ref().unwrap();
        let reconciled = store.prepare_access_notification(next_lease).await.unwrap();
        assert_eq!(reconciled.notification_key(), notifying.notification_key());
        if let Some(mut command) = original {
            let id = command.receipt.envelope.command_id.clone();
            assert_eq!(reconciled.phase, AgentAccessPhase::Notifying);
            assert_eq!(
                reconciled.progress.notification_command_id.as_ref(),
                Some(&id)
            );
            assert_eq!(
                store.prepare_access_notification(next_lease).await.unwrap(),
                reconciled
            );
            command.status = AgentResponseStatus::Failed;
            command.work.failure = Some(CommandFailure {
                code: CommandFailureCode::RuntimeUnavailable,
                at: layer2_core::now_rfc3339(),
            });
            store
                .agent_commands
                .replace_one(
                    doc! {"_id": id.as_str()},
                    crate::store::agent_commands::command_document(&command).unwrap(),
                )
                .await
                .unwrap();
            let settled = store
                .settle_access_notification(next_lease, &reconciled, &id)
                .await
                .unwrap();
            assert_eq!(settled.phase, AgentAccessPhase::Failed);
            assert_eq!(settled.progress.notification_command_id, Some(id));
            assert!(settled.lease.is_none());
        } else {
            assert_eq!(reconciled.phase, AgentAccessPhase::Failed);
            assert_eq!(
                reconciled.error.as_deref(),
                Some("agent_notification_runtime_changed")
            );
            assert!(reconciled.progress.notification_command_id.is_none());
            assert!(reconciled.lease.is_none());
        }
        assert_eq!(
            store.prepare_access_notification(next_lease).await,
            Err(AgentAccessError::Conflict)
        );
        assert_eq!(
            store.agent_commands.count_documents(doc! {}).await.unwrap(),
            u64::from(admitted_before_drift)
        );
        let AgentAccessDecision::Approved { authorization, .. } = record.decision.unwrap() else {
            panic!("fixture grant is approved");
        };
        let baseline = sandbox.credential.effective_reaches();
        let mut services = baseline.clone();
        services.push(ServiceId::new("calendar"));
        let subsequent = store
            .replace_agent_service_access(
                &sandbox.owner,
                &record.requester.agent_id,
                services,
                baseline.clone(),
                &baseline,
                authorization,
                "grant-after-revive",
            )
            .await
            .unwrap();
        let claimed = store
            .claim_access_request("subsequent-grant")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(claimed.id, subsequent.id);
        assert_eq!(
            store
                .grant_live_access_request_services(claimed.lease.as_ref().unwrap())
                .await
                .unwrap()
                .phase,
            AgentAccessPhase::Updating
        );
        client.database(&name).drop().await.unwrap();
    }
}

fn authority(digit: char) -> AgentAuthorizationRevision {
    AgentAuthorizationRevision {
        replay_principal: None,
        authority_id: format!("owner-api:{}:2000000000", digit.to_string().repeat(64)),
        policy_revision: 1,
        grant_revision: None,
    }
}

#[test]
fn owner_authorization_rejects_replay_principals_it_never_writes() {
    for id in ["personal:owner".into(), authority('a').authority_id] {
        let mut revision = authority('a');
        revision.authority_id = id;
        assert!(valid_owner_authorization(&revision));
        revision.replay_principal = Some("principal-a".into());
        assert!(!valid_owner_authorization(&revision));
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_expired_scope_consent_recovers_pending_rotation_without_rewriting_audit() {
    let (client, name, store, fixture) = super::super::tests::approved_scoped_fixture().await;
    store
        .fail_access_request(fixture.lease.as_ref().unwrap(), "fixture_complete")
        .await
        .unwrap();
    let before = store
        .get_sandbox(&fixture.requester.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let services = vec![ServiceId::new("github")];
    let first = store
        .replace_agent_service_access(
            &before.owner,
            &fixture.requester.agent_id,
            services.clone(),
            before.credential.effective_reaches(),
            &[],
            authority('a'),
            "initial-consent",
        )
        .await
        .unwrap();
    let claimed = store
        .claim_access_request("initial-worker")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first.id, claimed.id);
    store
        .grant_live_access_request_services(claimed.lease.as_ref().unwrap())
        .await
        .unwrap();
    let mut pending = store.get_sandbox(&before.id).await.unwrap().unwrap();
    assert!(pending.needs_service_access_credential());
    assert_eq!(pending.status, SandboxStatus::Active);
    let mut credential = pending.credential.current.clone().unwrap();
    credential.generation = pending.credential.next_generation().unwrap();
    pending.credential.key_generation = credential.generation;
    pending.credential.pending = Some(credential);
    pending.validate().unwrap();
    store
        .sandboxes
        .update_one(
            doc! {"_id":pending.id.as_str()},
            doc! {"$set":crate::store::sandboxes::sandbox_replacement_fields(&pending).unwrap()},
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .replace_agent_service_access(
                &before.owner,
                &fixture.requester.agent_id,
                services.clone(),
                services.clone(),
                &[],
                authority('b'),
                "renew-consent",
            )
            .await,
        Err(AgentAccessError::Conflict)
    );
    let failed = store
        .fail_access_request(claimed.lease.as_ref().unwrap(), "owner_authority_revoked")
        .await
        .unwrap();
    use crate::sandbox::worker::credential_rotation::{
        CredentialMaintenanceGrant, HISTORICAL_CREDENTIAL_WIRE_FENCE,
    };
    let runtime = pending.runtime.as_ref().unwrap();
    let filter = doc! {"_id": pending.id.as_str()};
    store
        .sandboxes
        .update_one(
            filter.clone(),
            doc! {"$set": {
                "owner_epoch": 2_i64,
                "shard_id": i32::from(layer2_core::sandbox_shard_id(pending.id.as_str())),
            }},
        )
        .await
        .unwrap();
    let active_claim = CredentialMaintenanceGrant {
        member: "stale-renewal-worker".into(),
        owner_epoch: 2,
        generation: i64::try_from(runtime.provision_generation.unwrap()).unwrap(),
        boot_id: runtime.boot_id.clone().unwrap(),
        write_fence: i64::try_from(
            pending
                .operation_lease()
                .map_or(HISTORICAL_CREDENTIAL_WIRE_FENCE, |lease| lease.op_fence),
        )
        .unwrap(),
        lease_until_ms: store
            .sandbox_phases("active")
            .server_time_ms()
            .await
            .unwrap()
            + 15_000,
    };
    assert!(store
        .claim_credential_maintenance(&pending, &active_claim)
        .await
        .unwrap());
    let renewed = store
        .replace_agent_service_access(
            &before.owner,
            &fixture.requester.agent_id,
            services.clone(),
            services.clone(),
            &[],
            authority('b'),
            "renew-consent",
        )
        .await
        .unwrap();
    store
        .defer_credential_renewal(&pending, &active_claim, true)
        .await
        .unwrap();
    let row = store.sandboxes.find_one(filter).await.unwrap().unwrap();
    assert!(!row.contains_key("credential_renewal"));
    assert!(!row.contains_key("credential_maintenance"));
    assert_eq!(renewed.phase, AgentAccessPhase::Updating);
    assert_eq!(renewed.progress.sandbox_operation_fence, Some(0));
    assert_eq!(
        renewed.progress.renewed_from.as_deref(),
        Some(failed.id.as_str())
    );
    assert_eq!(
        renewed.progress.grant_generation_floor,
        failed.progress.grant_generation_floor
    );
    assert_eq!(
        store.agent_access_request(&failed.id).await.unwrap(),
        Some(failed.clone())
    );
    assert_eq!(
        store.get_sandbox(&before.id).await.unwrap(),
        Some(pending.clone())
    );
    let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert_eq!(
        reopened
            .credential_scope_authorization(&pending)
            .await
            .unwrap(),
        Some(authority('b'))
    );
    assert_eq!(
        reopened
            .replace_agent_service_access(
                &before.owner,
                &fixture.requester.agent_id,
                services.clone(),
                services.clone(),
                &[],
                authority('b'),
                "renew-consent",
            )
            .await
            .unwrap(),
        renewed
    );
    assert_eq!(
        reopened
            .replace_agent_service_access(
                &before.owner,
                &fixture.requester.agent_id,
                services.clone(),
                services,
                &[],
                authority('c'),
                "competing-renewal",
            )
            .await,
        Err(AgentAccessError::Conflict)
    );

    // Authority selection rejects corrupt history instead of guessing by time.
    assert_eq!(
        latest_consent(vec![renewed.clone(), failed.clone()], &pending).unwrap(),
        Some(renewed.clone())
    );
    assert_eq!(
        latest_consent(vec![renewed.clone()], &pending),
        Err(AgentAccessError::Invalid)
    );
    let mut fork = renewed.clone();
    fork.id = "fork".into();
    assert_eq!(
        latest_consent(vec![failed.clone(), renewed.clone(), fork], &pending),
        Err(AgentAccessError::Invalid)
    );
    let mut cycle = failed.clone();
    cycle.progress.renewed_from = Some(renewed.id.clone());
    assert_eq!(
        latest_consent(vec![cycle, renewed.clone()], &pending),
        Err(AgentAccessError::Invalid)
    );
    let mut unapproved = renewed.clone();
    unapproved.decision = None;
    assert_eq!(
        latest_consent(vec![failed.clone(), unapproved.clone()], &pending),
        Err(AgentAccessError::Conflict)
    );
    unapproved.requester.owner = SubjectId::new("foreign");
    assert_eq!(
        latest_consent(vec![failed.clone(), unapproved], &pending),
        Err(AgentAccessError::Invalid)
    );
    assert_eq!(
        latest_consent(vec![failed.clone(), renewed.clone(), renewed], &pending),
        Err(AgentAccessError::Invalid)
    );
    client.database(&name).drop().await.unwrap();
}

#[test]
fn proxy_approval_accepts_an_outside_key_and_rejects_the_entire_target_sandbox() {
    use crate::store::sandbox_credentials::approval::allows_agent_approve_own_sandbox;
    let held = ["current", "pending", "revoking", "provided-supplied"];
    let allows =
        |key, hash, unresolved| allows_agent_approve_own_sandbox(key, Some(hash), held, unresolved);
    assert!(!allows_agent_approve_own_sandbox("", None, [], false));
    assert!(!allows_agent_approve_own_sandbox(
        "outside", None, held, false
    ));
    assert!(allows_agent_approve_own_sandbox(
        "chat",
        None,
        ["current"],
        false
    ));
    assert!(allows("outside", "different", false));
    assert!(allows("other-sandbox", "different", false));
    for id in ["current", "pending", "revoking"] {
        assert!(!allows(id, "different", false));
    }
    assert!(!allows("outside", "supplied", false));
    assert!(!allows("outside", "different", true));
}

#[test]
fn proxy_approval_keeps_plain_and_github_authority_separate() {
    use super::super::proxy_approval::plain_approval;
    assert!(plain_approval(false, &[ServiceId::new("service")]));
    assert!(!plain_approval(true, &[ServiceId::new("service")]));
    assert!(!plain_approval(
        false,
        &[ServiceId::new(crate::trigger::GITHUB_SERVICE)]
    ));
}

#[test]
fn proxy_approval_refuses_extra_services() {
    use super::super::proxy_approval::within_scope;
    let services = |names: &[&str]| {
        names
            .iter()
            .map(|id| ServiceId::new(*id))
            .collect::<Vec<_>>()
    };
    let valid = |ids: &[&str]| {
        within_scope(
            &services(ids),
            &services(&["base"]),
            &services(&["base", "current"]),
            &["new".into()],
        )
    };
    assert!(valid(&["base", "current", "new"]));
    assert!(!valid(&["base", "current", "new", "extra"]));
    // An incomplete list adds nothing. The transaction refuses it as invalid.
    assert!(valid(&["base", "new"]));
    assert!(valid(&["base", "current"]));
}

#[test]
fn proxy_approval_scopes_the_lookup_to_owner_agent_and_request() {
    let query = super::super::decisions::approval_filter(
        &SubjectId::new("owner"),
        &AgentId("agent".into()),
        "request",
    );
    assert_eq!(query.get_str("record.requester.owner").unwrap(), "owner");
    assert_eq!(query.get_str("record.requester.agent_id").unwrap(), "agent");
    assert_eq!(query.get_str("_id").unwrap(), "request");
}

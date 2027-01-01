use super::*;
use layer2_core::{
    ActivityQuery, ActivityRecord, ActivityStore, DetailKey, PlatformSettingsStore, StoreError,
    StoredPlatformSettings,
};

pub(super) async fn enable(
    client: &Client,
    name: &str,
) -> (
    crate::store::settings::MongoPlatformSettingsStore,
    StoredPlatformSettings,
) {
    let settings = crate::store::settings::MongoPlatformSettingsStore::open(client, name)
        .await
        .unwrap();
    let current = settings.read().await.unwrap();
    let mut enabled = current.settings;
    enabled.inactivity.auto_pause_enabled = true;
    enabled.inactivity.grace_started_at = Some(IDLE_AT.into());
    let stored = settings.replace(current.revision, &enabled).await.unwrap();
    (settings, stored)
}

pub(super) fn global(id: &SandboxId) -> SandboxInactivityPauseRequest {
    SandboxInactivityPauseRequest {
        auto_pause_enabled: true,
        expected_policy_revision: None,
        ..pause(id)
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn always_on_approval_after_preview_fences_both_automatic_and_operator_pause() {
    use layer2_core::sandbox::store::InactivityPauseCause;
    for cause in [
        InactivityPauseCause::Inactivity,
        InactivityPauseCause::OperatorInactivity,
    ] {
        let (client, name, store) = database().await;
        let (sandbox, ready) = fixture(&store, "sbx_approval_race").await;
        let (_, policy) = enable(&client, &name).await;
        let replica = MongoSandboxStore::open(&client, &name).await.unwrap();
        store.install_sandbox_admission_routing_fixture().unwrap();
        replica.install_sandbox_admission_routing_fixture().unwrap();
        let request = SandboxInactivityPauseRequest {
            cause,
            expected_policy_revision: Some(policy.revision),
            ..global(&sandbox.id)
        };
        assert_eq!(
            store
                .preview_inactivity_pause(request.clone())
                .await
                .unwrap(),
            SandboxMaintenanceOutcome::Scheduled
        );
        let mut session = client.start_session().await.unwrap();
        start_transaction(&mut session).await.unwrap();
        evidence::live_activities(&store, &[ready], &mut session, LATER)
            .await
            .unwrap();
        let approved = replica
            .set_sandbox_always_on(sandbox.id.clone(), sandbox.revision, true)
            .await
            .unwrap();
        let result = transaction::apply(
            &store,
            &MaintenanceRequest::Inactivity(request.clone()),
            &mut session,
        )
        .await;
        assert!(matches!(result, Err(ApplyError::Driver(error)) if is_transient(&error)));
        let _ = session.abort_transaction().await;
        assert_eq!(
            store
                .schedule_inactivity_pause(request.clone())
                .await
                .unwrap(),
            SandboxMaintenanceOutcome::NotEligible
        );
        assert_eq!(
            store.get_sandbox(&sandbox.id).await.unwrap(),
            Some(approved.clone())
        );
        assert!(store
            .sandbox_events(&sandbox.id, 0, 100)
            .await
            .unwrap()
            .is_empty());
        replica
            .set_sandbox_always_on(sandbox.id.clone(), approved.revision, false)
            .await
            .unwrap();
        assert_eq!(
            store.schedule_inactivity_pause(request).await.unwrap(),
            SandboxMaintenanceOutcome::Scheduled
        );
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn historical_availability_survives_enablement_grace_and_store_restart() {
    use crate::store::schema::DOCUMENT_SCHEMA_VERSION;
    use mongodb::bson::Document;
    for preference in [None, Some(false), Some(true)] {
        let (client, name, store) = database().await;
        let mut sandbox = active_sandbox("sbx_historical");
        sandbox.profile.always_on = preference;
        store.create_sandbox(sandbox.clone()).await.unwrap();
        let ready = ready_agent(&sandbox, "agt_historical");
        insert_agent(&store, &ready, IDLE_AT).await;
        let rows = client
            .database(&name)
            .collection::<Document>("sandbox_retained_availability");
        let historical = doc! {
            "_id": sandbox.id.as_str(), "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "owner": sandbox.owner.as_str(), "sandbox_created_at": &sandbox.created_at,
            "profile_id": sandbox.profile.id.as_str(), "always_keep_alive": true,
        };
        rows.insert_one(historical.clone()).await.unwrap();
        for request in [pause(&sandbox.id), global(&sandbox.id)] {
            assert_eq!(
                store.schedule_inactivity_pause(request).await.unwrap(),
                SandboxMaintenanceOutcome::NotEligible
            );
        }
        let (settings, mut policy) = enable(&client, &name).await;
        policy.settings.inactivity.grace_started_at = Some(LATER.into());
        let policy = settings
            .replace(policy.revision, &policy.settings)
            .await
            .unwrap();
        let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
        let reopened_settings =
            crate::store::settings::MongoPlatformSettingsStore::open(&client, &name)
                .await
                .unwrap();
        assert_eq!(reopened_settings.read().await.unwrap(), policy);
        let before_grace = SandboxInactivityPauseRequest {
            requested_at: "2026-09-05T00:44:59Z".into(),
            ..global(&sandbox.id)
        };
        assert_eq!(
            reopened
                .schedule_inactivity_pause(before_grace)
                .await
                .unwrap(),
            SandboxMaintenanceOutcome::NotEligible
        );
        assert_eq!(
            reopened.get_sandbox(&sandbox.id).await.unwrap(),
            Some(sandbox.clone())
        );
        let after_grace = SandboxInactivityPauseRequest {
            requested_at: "2026-09-05T00:45:00Z".into(),
            ..global(&sandbox.id)
        };
        let expected = if preference == Some(true) {
            SandboxMaintenanceOutcome::NotEligible
        } else {
            SandboxMaintenanceOutcome::Scheduled
        };
        assert_eq!(
            reopened
                .schedule_inactivity_pause(after_grace)
                .await
                .unwrap(),
            expected
        );
        let after = reopened.get_sandbox(&sandbox.id).await.unwrap().unwrap();
        assert_eq!(after.profile, sandbox.profile);
        assert_eq!(after.runtime, sandbox.runtime);
        assert_eq!(after.id, sandbox.id);
        assert_eq!(reopened.get_agent(&ready.id).await.unwrap(), Some(ready));
        assert_eq!(rows.find_one(doc! {}).await.unwrap(), Some(historical));
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn preview_preserves_all_documents_for_eligible_and_corrupt_legacy_evidence() {
    use mongodb::bson::Document;
    async fn snapshot(
        client: &Client,
        name: &str,
    ) -> std::collections::BTreeMap<String, Vec<Document>> {
        let db = client.database(name);
        let mut snapshot = std::collections::BTreeMap::new();
        for collection in db.list_collection_names().await.unwrap() {
            let documents = db
                .collection::<Document>(&collection)
                .find(doc! {})
                .sort(doc! {"_id": 1})
                .await
                .unwrap()
                .try_collect()
                .await
                .unwrap();
            snapshot.insert(collection, documents);
        }
        snapshot
    }
    let (client, name, store) = database().await;
    let (sandbox, ready) = fixture(&store, "sbx_preview_integrity").await;
    enable(&client, &name).await;
    for corrupt in [false, true] {
        if corrupt {
            store
                .agent_log
                .delete_one(doc! {"agent_id": ready.id.as_str()})
                .await
                .unwrap();
        }
        let before = snapshot(&client, &name).await;
        let result = store.preview_inactivity_pause(global(&sandbox.id)).await;
        if corrupt {
            assert!(matches!(
                result,
                Err(SandboxStoreError::SequenceConflict | SandboxStoreError::Corrupt(_))
            ));
        } else {
            assert_eq!(result.unwrap(), SandboxMaintenanceOutcome::Scheduled);
        }
        assert_eq!(snapshot(&client, &name).await, before);
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn corrupt_evidence_is_read_only_in_preview_and_quarantined_by_scheduling() {
    use crate::store::agent_log_integrity::{INTEGRITY_FIELD, QUARANTINE_FIELD};
    use layer2_core::sandbox::store::InactivityPauseCause;
    use mongodb::bson::Document;
    for invalid_metadata in [false, true] {
        for cause in [
            InactivityPauseCause::Inactivity,
            InactivityPauseCause::OperatorInactivity,
        ] {
            let (client, name, store) = database().await;
            let (sandbox, ready) = fixture(&store, "sbx_corrupt_evidence").await;
            enable(&client, &name).await;
            let filter = doc! {"_id": ready.id.as_str()};
            if invalid_metadata {
                store
                    .agents
                    .update_one(
                        filter.clone(),
                        doc! {"$set": {INTEGRITY_FIELD: {"format": 1_i64}}},
                    )
                    .await
                    .unwrap();
            } else {
                store
                    .agent_log
                    .delete_one(doc! {"agent_id": ready.id.as_str()})
                    .await
                    .unwrap();
            }
            let db = client.database(&name);
            let mut before = std::collections::BTreeMap::new();
            for collection in db.list_collection_names().await.unwrap() {
                let documents: Vec<Document> = db
                    .collection(&collection)
                    .find(doc! {})
                    .sort(doc! {"_id": 1})
                    .await
                    .unwrap()
                    .try_collect()
                    .await
                    .unwrap();
                before.insert(collection, documents);
            }
            let request = SandboxInactivityPauseRequest {
                cause,
                ..global(&sandbox.id)
            };
            let preview = store.preview_inactivity_pause(request.clone()).await;
            assert!(matches!(
                preview,
                Err(SandboxStoreError::SequenceConflict | SandboxStoreError::Corrupt(_))
            ));
            assert_eq!(
                db.list_collection_names().await.unwrap().len(),
                before.len()
            );
            for (collection, documents) in &before {
                let after: Vec<Document> = db
                    .collection(collection)
                    .find(doc! {})
                    .sort(doc! {"_id": 1})
                    .await
                    .unwrap()
                    .try_collect()
                    .await
                    .unwrap();
                assert_eq!(&after, documents, "preview mutated {collection}");
            }
            let result = store.schedule_inactivity_pause(request).await;
            assert_eq!(result, preview);
            let mut quarantined = store.agents.find_one(filter).await.unwrap().unwrap();
            assert_eq!(quarantined.remove(QUARANTINE_FIELD), Some(doc! {
                "format": 1_i64, "reason": "integrity_validation_failed", "observed_head": 1_i64,
            }.into()));
            assert_eq!(
                &quarantined,
                before.get(store.agents.name()).unwrap().first().unwrap()
            );
            assert_eq!(store.get_sandbox(&sandbox.id).await.unwrap(), Some(sandbox));
            assert!(store
                .sandbox_events(&ready.sandbox_id, 0, 100)
                .await
                .unwrap()
                .is_empty());
            client.database(&name).drop().await.unwrap();
        }
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn global_policy_revision_fences_disable_threshold_and_grace_races() {
    for change in ["disable", "threshold", "grace"] {
        let (client, name, store) = database().await;
        let (sandbox, ready) = fixture(&store, "sbx_policy_race").await;
        let (settings, mut policy) = enable(&client, &name).await;
        let mut session = client.start_session().await.unwrap();
        start_transaction(&mut session).await.unwrap();
        evidence::live_activities(&store, &[ready], &mut session, LATER)
            .await
            .unwrap();
        match change {
            "disable" => policy.settings.inactivity.auto_pause_enabled = false,
            "threshold" => policy.settings.inactivity.pause_after_seconds = 3600,
            _ => policy.settings.inactivity.grace_started_at = Some(LATER.into()),
        }
        settings
            .replace(policy.revision, &policy.settings)
            .await
            .unwrap();
        let result = transaction::apply(
            &store,
            &MaintenanceRequest::Inactivity(global(&sandbox.id)),
            &mut session,
        )
        .await;
        assert!(
            matches!(result, Err(ApplyError::Driver(error)) if is_transient(&error)),
            "{change}"
        );
        let _ = session.abort_transaction().await;
        assert_eq!(
            store
                .schedule_inactivity_pause(global(&sandbox.id))
                .await
                .unwrap(),
            SandboxMaintenanceOutcome::NotEligible
        );
        assert_eq!(store.get_sandbox(&sandbox.id).await.unwrap(), Some(sandbox));
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn global_preview_aborts_fences_and_missing_disabled_or_unknown_policy_fails_closed() {
    let (client, name, store) = database().await;
    let (sandbox, _) = fixture(&store, "sbx_policy_preview").await;
    assert_eq!(
        store
            .schedule_inactivity_pause(global(&sandbox.id))
            .await
            .unwrap(),
        SandboxMaintenanceOutcome::NotEligible
    );
    let (settings, policy) = enable(&client, &name).await;
    let before = store
        .budget_settings
        .find_one(doc! {"_id":"platform"})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        store
            .preview_inactivity_pause(global(&sandbox.id))
            .await
            .unwrap(),
        SandboxMaintenanceOutcome::Scheduled
    );
    assert_eq!(
        store
            .budget_settings
            .find_one(doc! {"_id":"platform"})
            .await
            .unwrap()
            .unwrap(),
        before
    );
    assert_eq!(settings.read().await.unwrap(), policy);
    assert_eq!(
        store.get_sandbox(&sandbox.id).await.unwrap(),
        Some(sandbox.clone())
    );
    assert_eq!(
        store
            .schedule_inactivity_pause(global(&sandbox.id))
            .await
            .unwrap(),
        SandboxMaintenanceOutcome::Scheduled
    );
    let after = store
        .budget_settings
        .find_one(doc! {"_id":"platform"})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after.get_i64("inactivity_admission_fence").unwrap(), 1);
    assert_eq!(settings.read().await.unwrap(), policy);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn operator_bypasses_only_grace_and_refuses_stale_or_corrupt_policy() {
    use layer2_core::sandbox::store::InactivityPauseCause;
    let (client, name, store) = database().await;
    let (sandbox, _) = fixture(&store, "sbx_operator_policy").await;
    let (settings, mut policy) = enable(&client, &name).await;
    policy.settings.inactivity.grace_started_at = Some(LATER.into());
    let policy = settings
        .replace(policy.revision, &policy.settings)
        .await
        .unwrap();
    let ordinary = global(&sandbox.id);
    let operator = SandboxInactivityPauseRequest {
        cause: InactivityPauseCause::OperatorInactivity,
        expected_policy_revision: Some(policy.revision),
        ..ordinary.clone()
    };
    assert_eq!(
        store.preview_inactivity_pause(ordinary).await.unwrap(),
        SandboxMaintenanceOutcome::NotEligible
    );
    assert_eq!(
        store
            .preview_inactivity_pause(operator.clone())
            .await
            .unwrap(),
        SandboxMaintenanceOutcome::Scheduled
    );
    let stale = SandboxInactivityPauseRequest {
        expected_policy_revision: Some(policy.revision - 1),
        ..operator.clone()
    };
    assert_eq!(
        store.schedule_inactivity_pause(stale).await.unwrap(),
        SandboxMaintenanceOutcome::NotEligible
    );
    let mut updated = policy.settings.clone();
    updated.inactivity.auto_pause_enabled = false;
    settings.replace(policy.revision, &updated).await.unwrap();
    assert_eq!(
        store
            .schedule_inactivity_pause(operator.clone())
            .await
            .unwrap(),
        SandboxMaintenanceOutcome::NotEligible
    );
    store
        .budget_settings
        .update_one(
            doc! {"_id":"platform"},
            doc! {"$set":{"settings.inactivity.pause_after_seconds":"unknown"}},
        )
        .await
        .unwrap();
    assert!(store.schedule_inactivity_pause(operator).await.is_err());
    assert_eq!(store.get_sandbox(&sandbox.id).await.unwrap(), Some(sandbox));
    client.database(&name).drop().await.unwrap();
}

/// Observe the parent once the operator intent is durable and before the
/// maintenance store is asked to schedule anything.
struct IntentProbe {
    durable: Arc<crate::store::activity::MongoActivityStore>,
    store: MongoSandboxStore,
    sandbox_id: SandboxId,
    observed: std::sync::Mutex<Vec<(SandboxStatus, bool, usize)>>,
}

#[async_trait::async_trait]
impl ActivityStore for IntentProbe {
    async fn append(&self, record: &ActivityRecord) -> Result<(), StoreError> {
        self.durable.append(record).await?;
        if record.detail.get(DetailKey::Status) == Some("requested") {
            let (store, id) = (&self.store, &self.sandbox_id);
            let parent = store.get_sandbox(id).await.unwrap().unwrap();
            let events = store.sandbox_events(id, 0, 100).await.unwrap();
            let pending = parent.in_flight_operation().is_some();
            let snapshot = (parent.status, pending, events.len());
            self.observed.lock().unwrap().push(snapshot);
        }
        Ok(())
    }

    async fn list(
        &self,
        query: &ActivityQuery,
    ) -> Result<layer2_core::Page<ActivityRecord>, StoreError> {
        self.durable.list(query).await
    }
}

fn audit_record<'a>(records: &'a [ActivityRecord], status: &str) -> &'a ActivityRecord {
    records
        .iter()
        .find(|record| record.detail.get(DetailKey::Status) == Some(status))
        .unwrap()
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
fn operator_pause_idle_now_requires_complete_pinned_roster() {
    crate::dependency_test_support::on_test_stack(|| async {
        use super::platform_stop_integration_tests::{majority_rows, pinned_roster};
        use crate::store::sandbox_mongo_integration_tests::sandbox_lifecycle_tests;
        use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
        use layer2_core::sandbox::store::InactivityPauseCause;
        use layer2_core::sandbox::{InactivityPauseRefusal, SandboxAutoPauseService};
        use layer2_core::{
            ActivityOutcome, ActivityService, ActivityTarget, Authorization, Caller, Capability,
            PlatformSettingsService,
        };
        for complete in [false, true] {
            let (client, name, store) = database().await;
            let (parent, agents) = pinned_roster(&store, "sbx_op_roster", complete).await;
            let (settings, mut policy) = enable(&client, &name).await;
            // Enablement grace is active for the whole batch.
            policy.settings.inactivity.grace_started_at = Some(layer2_core::now_rfc3339());
            let policy = settings
                .replace(policy.revision, &policy.settings)
                .await
                .unwrap();
            let ordinary = SandboxInactivityPauseRequest {
                sandbox_id: parent.id.clone(),
                requested_at: layer2_core::now_rfc3339(),
                pause_after_seconds: policy.settings.inactivity.pause_after_seconds,
                auto_pause_enabled: true,
                expected_policy_revision: Some(policy.revision),
                cause: InactivityPauseCause::Inactivity,
            };
            let ordinary = store
                .preview_inactivity_pause_with_reason(ordinary)
                .await
                .unwrap();
            assert_eq!(ordinary.outcome, SandboxMaintenanceOutcome::NotEligible);
            assert_eq!(ordinary.refusal, Some(InactivityPauseRefusal::PolicyGrace));
            let durable = Arc::new(
                crate::store::activity::open(&client, &name, std::time::Duration::from_secs(86400))
                    .await
                    .unwrap(),
            );
            let probe = Arc::new(IntentProbe {
                durable: durable.clone(),
                store: store.clone(),
                sandbox_id: parent.id.clone(),
                observed: Default::default(),
            });
            let activity = ActivityService::new(probe.clone());
            let service = SandboxAutoPauseService::new(
                Arc::new(PlatformSettingsService::new(
                    Arc::new(settings),
                    activity.clone(),
                )),
                Arc::new(store.clone()),
                activity,
            );
            let caller = Caller {
                subject: SubjectId::new("operator-roster"),
                authorization: Authorization::new([Capability::ConfigurePlatform]),
            };
            let current = store.get_sandbox(&parent.id).await.unwrap().unwrap();
            assert_eq!(current.status, SandboxStatus::Active);
            let before = majority_rows(&store).await;
            let batch = service
                .batch(&caller, PageRequest::new(1, None).unwrap(), true)
                .await
                .unwrap();
            let rows = majority_rows(&store).await;
            assert!(batch.enabled);
            assert_eq!(batch.policy_revision, policy.revision);
            assert!(batch.refusals.is_empty());
            // Both arms durably record actor intent before any Pause admission.
            assert_eq!(
                *probe.observed.lock().unwrap(),
                [(SandboxStatus::Active, false, 0_usize)]
            );
            let records = durable.list(&ActivityQuery::default()).await.unwrap().items;
            assert_eq!(records.len(), 2);
            let (status, expected) = if complete {
                ("scheduled", ActivityOutcome::Succeeded)
            } else {
                let unknown = "auto_pause_outcome_unknown".to_owned();
                ("uncertain", ActivityOutcome::Failed(unknown))
            };
            let intent = audit_record(&records, "requested");
            let outcome = audit_record(&records, status);
            let target = Some(ActivityTarget::Resource(format!("sandbox:{}", parent.id)));
            assert_eq!(intent.actor.as_ref(), Some(&caller.subject));
            assert_eq!(intent.target, target);
            assert_eq!(
                intent.detail.get(DetailKey::Revision),
                Some(policy.revision.to_string().as_str())
            );
            assert_eq!(outcome.actor.as_ref(), Some(&caller.subject));
            assert_eq!(outcome.target, target);
            assert_eq!(outcome.outcome, expected);
            assert_eq!(
                outcome.detail.get(DetailKey::CorrelationId),
                Some(intent.id.0.as_str())
            );
            let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
            let after = reopened.get_sandbox(&parent.id).await.unwrap().unwrap();
            let events = reopened.sandbox_events(&parent.id, 0, 100).await.unwrap();
            if complete {
                // Grace refused the ordinary request; the operator request paused.
                assert_eq!((batch.scheduled, batch.failed, batch.skipped), (1, 0, 0));
                assert_eq!(batch.next, None);
                assert_eq!(after.status, SandboxStatus::Pausing);
                let seconds = policy.settings.inactivity.pause_after_seconds;
                assert_eq!(
                    after.lifecycle.paused_notice,
                    Some(inactivity_pause_notice(seconds))
                );
                let lease = after.in_flight_operation().unwrap();
                assert_eq!(lease.op_kind, MajorOpKind::PauseSandbox);
                assert_eq!(lease.phase, OpExecPhase::Executing);
                assert_eq!(events.len(), 1);
                assert_eq!(
                    events[0].kind,
                    SandboxEventKind::StatusChanged {
                        from: SandboxStatus::Active,
                        to: SandboxStatus::Pausing,
                    }
                );
                assert_eq!(events[0].appended_at, intent.at);
                sandbox_lifecycle_tests::assert_parked_cohort(&reopened, &agents, lease).await;
            } else {
                assert_eq!((batch.scheduled, batch.failed, batch.skipped), (0, 1, 0));
                assert_eq!(batch.next.as_deref(), Some(""));
                assert_eq!(rows, before);
                assert_eq!(after, current);
                assert!(after.in_flight_operation().is_none());
                assert!(events.is_empty());
            }
            client.database(&name).drop().await.unwrap();
        }
    });
}

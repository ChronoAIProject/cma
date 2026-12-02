use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn listing_and_placement_stats_are_bounded_owned_and_filter_bound() {
    let seed = seeded("launch_listing").await;
    let public = published(&seed, "listing").await;
    let placement = PlacementId("plc_readme".into());
    let mut oldest = launch_at(&public, '1', 'a', NOW);
    oldest.id = LaunchId("lch_page_oldest".into());
    oldest.placement_id = Some(placement.clone());
    let oldest = admit_candidate(&seed, &public, oldest).await;
    let mut middle = launch_at(&public, '2', 'b', LATER);
    middle.id = LaunchId("lch_page_middle".into());
    middle.placement_id = Some(placement.clone());
    let middle = admit_candidate(&seed, &public, middle).await;
    let mut newest = launch_at(&public, '3', 'c', LATEST);
    newest.id = LaunchId("lch_page_newest".into());
    let newest = admit_candidate(&seed, &public, newest).await;

    let request = LaunchPageRequest {
        limit: 2,
        cursor: None,
        trigger: Some(public.trigger_id.clone()),
        state: Some(LaunchState::Draft),
    };
    let first = seed
        .store
        .list_launches(&oldest.owner, &request)
        .await
        .unwrap();
    assert_eq!(first.items, vec![newest, middle]);
    let second = seed
        .store
        .list_launches(
            &oldest.owner,
            &LaunchPageRequest {
                cursor: first.next.clone(),
                ..request.clone()
            },
        )
        .await
        .unwrap();
    assert_eq!(second.items, vec![oldest.clone()]);
    assert!(second.next.is_none());
    assert!(seed
        .store
        .list_launches(&SubjectId::new("other"), &request)
        .await
        .unwrap()
        .items
        .is_empty());
    assert_eq!(
        seed.store
            .list_launches(
                &oldest.owner,
                &LaunchPageRequest {
                    cursor: first.next,
                    state: None,
                    ..request
                },
            )
            .await,
        Err(LaunchStoreError::InvalidCursor)
    );

    let placement_stats = seed
        .store
        .placement_stats(&public.trigger_id)
        .await
        .unwrap();
    assert_eq!(placement_stats.len(), 2);
    assert_eq!(
        placement_stats
            .iter()
            .find(|stats| stats.placement_id.is_none())
            .map(|stats| stats.launches_total),
        Some(1)
    );
    assert_eq!(
        placement_stats
            .iter()
            .find(|stats| stats.placement_id.as_ref() == Some(&placement))
            .map(|stats| stats.launches_total),
        Some(2)
    );
    seed.client.database(&seed.database).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn wakeable_blocked_launches_are_due_and_claimable_in_mongo() {
    let seed = seeded("launch_wakeable_blocks").await;
    let public = published(&seed, "wakeable_blocks").await;
    let service = ServiceId::new("github");
    let reasons = [
        ('1', 'a', LaunchBlockedReason::OrchestrationPaused),
        ('2', 'b', LaunchBlockedReason::SandboxPausedReviving),
        (
            '3',
            'c',
            LaunchBlockedReason::ConnectionRequired {
                service: service.clone(),
            },
        ),
    ];
    let mut ids = Vec::new();
    for (key, fingerprint, reason) in reasons {
        let mut candidate = launch(&public, key, fingerprint);
        if matches!(reason, LaunchBlockedReason::ConnectionRequired { .. }) {
            candidate.requirements.services.push(ServiceRequirement {
                service: service.clone(),
                state: ServiceRequirementState::Satisfied,
            });
        }
        let mut current = admit_candidate(&seed, &public, candidate).await;
        let expected = current.revision;
        current
            .start(LaunchConfirmation {
                surface: LaunchConsentSurface::Landing,
                trust_confirmed_digest: None,
                acknowledgements: vec![],
                confirmed_at: NOW.into(),
            })
            .unwrap();
        current = seed
            .store
            .commit_launch(LaunchCommit {
                expected_revision: expected,
                launch: current,
                event_at: NOW.into(),
                events: vec![LaunchEventKind::ConfirmationRecorded],
            })
            .await
            .unwrap();
        let claimed = seed
            .store
            .claim_launch(&current.id, "worker-a", NOW.into(), LATER.into())
            .await
            .unwrap()
            .unwrap();
        let fence = claimed.work.lease.as_ref().unwrap().fence;
        let mut blocked = claimed.clone();
        let refresh = matches!(reason, LaunchBlockedReason::ConnectionRequired { .. }).then(|| {
            layer2_core::trigger_domain::LaunchRequirementRefresh {
                service: service.clone(),
                state: ServiceRequirementState::Missing,
                checked_at: NOW.into(),
            }
        });
        let events = blocked
            .block_worker_launch("worker-a", fence, reason, refresh, LATER.into(), NOW.into())
            .unwrap();
        let blocked = seed
            .store
            .commit_launch(LaunchCommit {
                expected_revision: claimed.revision,
                launch: blocked,
                event_at: NOW.into(),
                events,
            })
            .await
            .unwrap();
        ids.push(blocked.id);
    }

    assert!(seed.store.due_launches(NOW, 10).await.unwrap().is_empty());
    let due = seed.store.due_launches(LATER, 10).await.unwrap();
    assert_eq!(due.len(), 3);
    assert!(ids.iter().all(|id| due.contains(id)));
    for id in ids {
        assert!(seed
            .store
            .claim_launch(&id, "worker-b", LATER.into(), LATEST.into())
            .await
            .unwrap()
            .is_some());
    }
    seed.client.database(&seed.database).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn ready_admission_handoffs_indexes_and_corruption_are_strict() {
    let seed = seeded("launch_handoff").await;
    let ready_public = published(&seed, "ready_admission").await;
    let mut ready = launch(&ready_public, 'c', 'd');
    ready
        .start(LaunchConfirmation {
            surface: LaunchConsentSurface::Landing,
            trust_confirmed_digest: None,
            acknowledgements: vec![],
            confirmed_at: NOW.into(),
        })
        .unwrap();
    ready.transition(LaunchState::Ready, LATER.into()).unwrap();
    ready.first_message = FirstMessageDelivery::Completed;
    for step in &mut ready.steps {
        step.status = layer2_core::trigger_domain::LaunchStepStatus::Completed;
        step.started_at.get_or_insert_with(|| LATER.into());
        step.completed_at.get_or_insert_with(|| LATER.into());
    }
    ready.validate().unwrap();
    assert!(seed
        .store
        .admit_launch(LaunchAdmission {
            launch: ready,
            trigger: ready_public.clone(),
            events: vec![LaunchEventKind::Created],
        })
        .await
        .unwrap()
        .was_created());
    assert_eq!(
        stats(&seed, &ready_public).await,
        TriggerStats {
            launches_total: 1,
            agents_ready_total: 1,
        }
    );

    let public = published(&seed, "handoff").await;
    let launch = admit(&seed, &public).await;
    let handoff = ServiceConnectionHandoff {
        id: ServiceHandoffId("hnd_launch_test".into()),
        launch_id: launch.id.clone(),
        owner: launch.owner.clone(),
        service_id: ServiceId::new("github"),
        intent_id: "intent-one".into(),
        hosted_url: "https://connection.example/one".into(),
        expires_at: LATEST.into(),
        state: BrokerHandoffState::Pending,
        created_at: NOW.into(),
        updated_at: NOW.into(),
        external_id: "external-one".into(),
        revision: 1,
    };
    let created = seed.store.create_handoff(handoff.clone()).await.unwrap();
    let mut replay = handoff.clone();
    replay.id = ServiceHandoffId::generate();
    assert_eq!(seed.store.create_handoff(replay).await.unwrap(), created);
    assert!(seed
        .store
        .handoff(&created.id, &SubjectId::new("other"))
        .await
        .unwrap()
        .is_none());
    let mut changed = created.clone();
    changed.state = BrokerHandoffState::Satisfied;
    changed.updated_at = LATER.into();
    changed.revision = 2;
    assert_eq!(
        seed.store.save_handoff(1, changed.clone()).await.unwrap(),
        changed
    );
    assert!(matches!(
        seed.store.save_handoff(1, changed).await,
        Err(LaunchStoreError::Conflict { actual: 2, .. })
    ));

    let database = seed.client.database(&seed.database);
    for (collection, index) in [
        (LAUNCHES, "trigger_launches_owner_command"),
        (LAUNCH_EVENTS, "trigger_launch_events_launch_sequence"),
        (SERVICE_HANDOFFS, "service_connection_handoffs_owner_intent"),
    ] {
        assert!(database
            .collection::<Document>(collection)
            .list_index_names()
            .await
            .unwrap()
            .contains(&index.to_string()));
    }
    database
        .collection::<Document>(LAUNCHES)
        .update_one(
            doc! { "_id": launch.id.as_str() },
            doc! { "$set": { "work_ready_at": LATEST } },
        )
        .await
        .unwrap();
    assert!(matches!(
        seed.store.launch(&launch.id, &launch.owner).await,
        Err(LaunchStoreError::Corrupt(_))
    ));
    database
        .collection::<Document>(SERVICE_HANDOFFS)
        .update_one(
            doc! {"_id": created.id.as_str()},
            doc! {"$set": {"document_schema_version": 2_i64}},
        )
        .await
        .unwrap();
    let reopened =
        MongoTriggerDefinitionStore::open(&seed.client, &seed.database, Arc::clone(&seed.profiles))
            .await
            .unwrap();
    assert!(matches!(
        reopened.handoff(&created.id, &created.owner).await,
        Err(LaunchStoreError::Corrupt(_))
    ));
    assert!(matches!(
        crate::store::schema::refuse_unknown_versions(&database, &[SERVICE_HANDOFFS]).await,
        Err(layer2_core::StoreError::Malformed(_))
    ));
    database.drop().await.unwrap();
}

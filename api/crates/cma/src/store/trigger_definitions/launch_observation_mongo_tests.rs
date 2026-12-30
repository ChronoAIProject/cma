use super::*;
use layer2_core::trigger_domain::{
    LaunchStepStatus, LaunchWorkState, LaunchWorkStep, ResolvedResource,
};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn ready_observation_keeps_history_bounded_and_other_commits_validate_history() {
    let seed = seeded("ready_observation").await;
    let public = published(&seed, "ready_observation").await;
    let mut candidate = launch(&public, 'a', 'b');
    candidate
        .start(LaunchConfirmation {
            surface: LaunchConsentSurface::Landing,
            trust_confirmed_digest: None,
            acknowledgements: vec![],
            confirmed_at: NOW.into(),
        })
        .unwrap();
    candidate
        .transition(LaunchState::Ready, LATER.into())
        .unwrap();
    candidate.first_message = FirstMessageDelivery::Completed;
    for step in &mut candidate.steps {
        step.status = LaunchStepStatus::Completed;
        step.started_at.get_or_insert_with(|| LATER.into());
        step.completed_at.get_or_insert_with(|| LATER.into());
    }
    candidate.work = LaunchWorkState::new(LaunchWorkStep::Finish, LATER.into());
    let initial = admit_candidate(&seed, &public, candidate).await;
    let claimed = seed
        .store
        .claim_launch(&initial.id, "observer", LATER.into(), LATEST.into())
        .await
        .unwrap()
        .unwrap();
    let mut changed = claimed.clone();
    let events = changed
        .defer_worker_launch(
            "observer",
            claimed.work.lease.as_ref().unwrap().fence,
            LATEST.into(),
            LATER.into(),
        )
        .unwrap();
    assert!(events.is_empty());
    let commit = LaunchCommit {
        expected_revision: claimed.revision,
        launch: changed,
        event_at: LATER.into(),
        events,
    };
    let stored = seed.store.commit_launch(commit).await.unwrap();
    assert_eq!(stored.event_head, initial.event_head);
    assert_eq!(
        seed.store
            .launch_events(&stored.id, &stored.owner, 0, 200)
            .await
            .unwrap()
            .len(),
        1
    );

    seed.client
        .database(&seed.database)
        .collection::<Document>(LAUNCH_EVENTS)
        .delete_many(doc! { "launch_id": stored.id.as_str() })
        .await
        .unwrap();
    let mut completion = stored.clone();
    completion
        .transition(LaunchState::Completed, LATEST.into())
        .unwrap();
    assert!(matches!(
        seed.store
            .commit_launch(LaunchCommit {
                expected_revision: stored.revision,
                launch: completion,
                event_at: LATEST.into(),
                events: vec![]
            })
            .await,
        Err(LaunchStoreError::Corrupt(_))
    ));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn unchanged_sandbox_wait_survives_store_restart() {
    use mongodb::event::{command::CommandEvent, EventHandler};
    use mongodb::options::ClientOptions;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const NEXT: &str = "2026-09-05T04:03:00Z";
    let seed = seeded("launch_unchanged_wait").await;
    let public = published(&seed, "unchanged_wait").await;
    let mut candidate = launch(&public, 'a', 'b');
    candidate.resolution.sandbox =
        ResolvedResource::Reused(layer2_core::SandboxId("sbx_wait".into()));
    candidate
        .start(LaunchConfirmation {
            surface: LaunchConsentSurface::Landing,
            trust_confirmed_digest: None,
            acknowledgements: vec![],
            confirmed_at: NOW.into(),
        })
        .unwrap();
    candidate
        .transition(LaunchState::SandboxPending, NOW.into())
        .unwrap();
    candidate.work = LaunchWorkState::new(LaunchWorkStep::WaitForSandbox, NOW.into());
    let initial = admit_candidate(&seed, &public, candidate).await;
    let first = seed
        .store
        .claim_launch(&initial.id, "first", NOW.into(), LATER.into())
        .await
        .unwrap()
        .unwrap();
    let mut blocked = first.clone();
    let reason = LaunchBlockedReason::SandboxPausedReviving;
    let events = blocked
        .block_worker_launch(
            "first",
            first.work.lease.as_ref().unwrap().fence,
            reason.clone(),
            None,
            LATER.into(),
            NOW.into(),
        )
        .unwrap();
    assert!(events.contains(&LaunchEventKind::Blocked {
        reason: reason.clone()
    }));
    let blocked = seed
        .store
        .commit_launch(LaunchCommit {
            expected_revision: first.revision,
            launch: blocked,
            event_at: NOW.into(),
            events,
        })
        .await
        .unwrap();
    let original_history = seed
        .store
        .launch_events(&blocked.id, &blocked.owner, 0, 200)
        .await
        .unwrap();

    let event_commands = Arc::new(AtomicUsize::new(0));
    let observed = event_commands.clone();
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            let collection = match event.command_name.as_str() {
                "getMore" => event.command.get_str("collection"),
                "find" | "insert" => event.command.get_str(&event.command_name),
                _ => return,
            };
            if collection.ok() == Some(LAUNCH_EVENTS) {
                observed.fetch_add(1, Ordering::Relaxed);
            }
        }
    }));
    let client = mongodb::Client::with_options(options).unwrap();
    let store = MongoTriggerDefinitionStore::open(&client, &seed.database, seed.profiles.clone())
        .await
        .unwrap();
    let claimed = store
        .claim_launch(&blocked.id, "second", LATER.into(), NEXT.into())
        .await
        .unwrap()
        .unwrap();
    let fence = claimed.work.lease.as_ref().unwrap().fence;
    assert_eq!(fence, blocked.work.next_fence);
    let mut deferred = claimed.clone();
    assert!(
        deferred
            .defer_worker_sandbox_wait("first", fence, LATEST.into(), LATER.into())
            .is_err()
    );
    assert!(
        deferred
            .defer_worker_sandbox_wait("second", fence - 1, LATEST.into(), LATER.into())
            .is_err()
    );
    assert_eq!(deferred, claimed);
    deferred
        .defer_worker_sandbox_wait("second", fence, LATEST.into(), LATER.into())
        .unwrap();
    let mut expected = claimed.clone();
    expected.work.ready_at = LATEST.into();
    expected.work.lease = None;
    expected.updated_at = LATER.into();
    expected.revision += 1;
    assert_eq!(deferred, expected);

    let stored = store
        .commit_launch(LaunchCommit {
            expected_revision: claimed.revision,
            launch: deferred,
            event_at: LATER.into(),
            events: vec![],
        })
        .await
        .unwrap();
    assert_eq!(stored, expected);
    assert_eq!(event_commands.load(Ordering::Relaxed), 0);
    drop(store);
    drop(client);

    let restarted =
        MongoTriggerDefinitionStore::open(&seed.client, &seed.database, seed.profiles.clone())
            .await
            .unwrap();
    assert_eq!(
        restarted
            .launch(&stored.id, &stored.owner)
            .await
            .unwrap(),
        Some(stored.clone())
    );
    assert_eq!(
        restarted
            .launch_events(&stored.id, &stored.owner, 0, 200)
            .await
            .unwrap(),
        original_history
    );
    assert!(
        restarted
            .claim_launch(&stored.id, "third", LATER.into(), NEXT.into())
            .await
            .unwrap()
            .is_none()
    );
    let third = restarted
        .claim_launch(&stored.id, "third", LATEST.into(), NEXT.into())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        third.work.lease.as_ref().unwrap().fence,
        stored.work.next_fence
    );
    let mut resumed = third.clone();
    let events = resumed
        .resume_worker_launch(
            "third",
            third.work.lease.as_ref().unwrap().fence,
            reason.clone(),
            None,
            LATEST.into(),
        )
        .unwrap();
    let resumed = restarted
        .commit_launch(LaunchCommit {
            expected_revision: third.revision,
            launch: resumed,
            event_at: LATEST.into(),
            events,
        })
        .await
        .unwrap();
    assert!(resumed.blocked_reason.is_none());
    let new_events = restarted
        .launch_events(&resumed.id, &resumed.owner, stored.event_head, 200)
        .await
        .unwrap();
    assert!(new_events.iter().any(|event| event.kind
        == LaunchEventKind::Resumed {
            reason: reason.clone()
        }));
    seed.client.database(&seed.database).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn source_launch_is_oldest_and_scoped_to_owner_agent_and_trigger() {
    let seed = seeded("launch_agent_source").await;
    let public = published(&seed, "launch_agent_source").await;
    let other_trigger = published(&seed, "other_source").await;
    let id = layer2_core::AgentId("agt_prepared_source".into());
    let mut original = launch(&public, 'a', 'b');
    original.resolution = LaunchResolution {
        sandbox: ResolvedResource::Reused(layer2_core::SandboxId("sbx_source".into())),
        workspace: ResolvedResource::Reused(layer2_core::WorkspaceId("wks_source".into())),
        agent: ResolvedResource::Reused(id.clone()),
        choice_required: false,
    };
    let first = admit_candidate(&seed, &public, original.clone()).await;
    let mut next = launch_at(&other_trigger, 'c', 'd', LATER);
    next.resolution = original.resolution;
    let second = admit_candidate(&seed, &other_trigger, next).await;
    assert_eq!(
        seed.store
            .source_launch(&first.owner, &id, None)
            .await
            .unwrap()
            .unwrap()
            .id,
        first.id
    );
    assert_eq!(
        seed.store
            .source_launch(&first.owner, &id, Some(&other_trigger.trigger_id))
            .await
            .unwrap()
            .unwrap()
            .id,
        second.id
    );
    assert!(seed
        .store
        .source_launch(&SubjectId::new("stranger"), &id, None)
        .await
        .unwrap()
        .is_none());
    assert!(seed
        .store
        .source_launch(
            &first.owner,
            &layer2_core::AgentId("agt_absent".into()),
            None
        )
        .await
        .unwrap()
        .is_none());
}

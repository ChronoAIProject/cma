use super::*;
use crate::{
    channels::{
        mutation_fixture::{owner, Fixture},
        sender_stop::{operation, revokes_threads},
    },
    discord::RestError,
    records::mongo::sender_stop::SenderStopStage::{BarrierRecorded, ReceiptRecorded, Requested},
};
use cmaeg_core::channel::{Secret, Source};
use serde_json::json;
use std::{sync::Arc, time::Duration};

fn discord() -> ChannelDefinition {
    let mut definition: ChannelDefinition = serde_json::from_str(include_str!(
        "../../../cmaeg-core/tests/fixtures/channel.json"
    ))
    .unwrap();
    definition.sources = serde_json::from_value(json!([{
        "type":"discord", "bot_id":"77", "intents":37377,
        "admission":{"type":"all"}, "thread_lifecycle":true
    }]))
    .unwrap();
    definition.secrets.discord_bot_token = Some(Secret::new("fixture-discord"));
    definition
}

#[test]
fn revocation_triggers_without_sockets_cover_disable_rotation_removal_and_bot_replacement() {
    let current = discord();
    let mut renamed = current.clone();
    renamed.name = "another name".into();
    assert!(!revokes_threads(&current, &renamed));
    let mut disabled = current.clone();
    let Source::Discord {
        thread_lifecycle, ..
    } = &mut disabled.sources[0]
    else {
        panic!()
    };
    *thread_lifecycle = false;
    assert!(revokes_threads(&current, &disabled));
    assert!(!revokes_threads(&disabled, &current));
    for token in [None, Some(Secret::new("fixture-replacement"))] {
        let mut desired = current.clone();
        desired.secrets.discord_bot_token = token;
        assert!(revokes_threads(&current, &desired));
    }
    let mut removed = current.clone();
    removed.sources.clear();
    assert!(revokes_threads(&current, &removed));
    let mut replaced = current.clone();
    let Source::Discord { bot_id, .. } = &mut replaced.sources[0] else {
        panic!()
    };
    *bot_id = "78".into();
    assert!(revokes_threads(&current, &replaced));
}

#[tokio::test]
async fn management_revocations_drain_before_update_or_delete_succeeds() {
    for change in ["disable", "rotate", "remove", "delete"] {
        let fixture = Fixture::new(false, true).await;
        let mut state = fixture.state().await;
        state.native_discord_writes_enabled = true;
        state.native_discord_thread_lifecycle_enabled = true;
        let recording = Arc::get_mut(&mut state.sender_stop).unwrap().recording();
        let mut body = fixture.body();
        body["sources"] = serde_json::to_value(&discord().sources).unwrap();
        body["credentials"]["discord_bot_token"] = "fixture-discord".into();
        let creator = owner("alice", false);
        let created = create(
            &state,
            &creator,
            serde_json::from_value(body.clone()).unwrap(),
        )
        .await
        .unwrap();
        let mut permit = state
            .sender_stop
            .begin_dispatch(&created.definition, created.version, operation("archive"))
            .unwrap();
        permit.start().unwrap();
        let original_calls = fixture.peer.calls.lock().unwrap().len();
        let mut desired = body.clone();
        match change {
            "disable" => desired["sources"][0]["thread_lifecycle"] = false.into(),
            "rotate" => desired["credentials"]["discord_bot_token"] = "fixture-replacement".into(),
            "remove" => desired["sources"] = fixture.body()["sources"].clone(),
            _ => {}
        }
        let update_request = fixture.update(&desired, created.version, "Changed");
        let task_state = state.clone();
        let id = created.channel_id.clone();
        let version = created.version;
        let task = tokio::spawn(async move {
            if change == "delete" {
                delete(&task_state, &creator, &id, version)
                    .await
                    .map(|_| None)
            } else {
                update(&task_state, &creator, &id, update_request)
                    .await
                    .map(Some)
            }
        });
        tokio::time::timeout(Duration::from_secs(5), recording.requested.notified())
            .await
            .unwrap();
        assert!(state.sender_stop.is_closing(&created.definition));
        assert_eq!(*recording.stages.lock().unwrap(), [Requested]);
        assert!(!task.is_finished());
        assert_eq!(
            fixture.peer.calls.lock().unwrap().len(),
            original_calls + usize::from(change != "delete")
        );
        assert!(state
            .sender_stop
            .begin_dispatch(&created.definition, created.version, operation("late"))
            .is_err());
        permit.finish_dispatch(&Ok::<_, RestError>(()));
        let result = task.await.unwrap().unwrap();
        assert_eq!(
            *recording.stages.lock().unwrap(),
            [Requested, BarrierRecorded, ReceiptRecorded]
        );
        if let Some(updated) = result {
            assert!(state
                .sender_stop
                .begin_dispatch(&created.definition, created.version, operation("stale"))
                .is_err());
            assert!(state
                .sender_stop
                .begin_dispatch(
                    &updated.definition,
                    updated.record.version,
                    operation("fresh")
                )
                .is_ok());
        } else {
            assert!(state
                .sender_stop
                .begin_dispatch(
                    &created.definition,
                    created.version + 100,
                    operation("deleted")
                )
                .is_err());
        }
    }
}

#[tokio::test]
async fn failed_stop_evidence_prevents_management_publication_and_is_retryable() {
    let fixture = Fixture::new(false, true).await;
    let mut state = fixture.state().await;
    state.native_discord_writes_enabled = true;
    state.native_discord_thread_lifecycle_enabled = true;
    let recording = Arc::get_mut(&mut state.sender_stop).unwrap().recording();
    let mut body = fixture.body();
    body["sources"] = serde_json::to_value(&discord().sources).unwrap();
    body["credentials"]["discord_bot_token"] = "fixture-discord".into();
    let creator = owner("alice", false);
    let created = create(
        &state,
        &creator,
        serde_json::from_value(body.clone()).unwrap(),
    )
    .await
    .unwrap();
    let original_calls = fixture.peer.calls.lock().unwrap().len();
    *recording.fail.lock().unwrap() = Some(ReceiptRecorded);
    body["sources"][0]["thread_lifecycle"] = false.into();
    assert!(update(
        &state,
        &creator,
        &created.channel_id,
        fixture.update(&body, created.version, "Changed")
    )
    .await
    .is_err());
    assert_eq!(
        *recording.stages.lock().unwrap(),
        [Requested, BarrierRecorded]
    );
    assert_eq!(fixture.peer.calls.lock().unwrap().len(), original_calls + 1);
    let loaded = load(&state, &creator, &created.channel_id).await.unwrap();
    assert!(loaded.record.version > created.version);
    assert_eq!(
        super::super::mutation::original_version(&loaded.definition, loaded.record.version),
        created.version
    );
    assert!(matches!(
        loaded.definition.sources[0],
        Source::Discord {
            thread_lifecycle: true,
            ..
        }
    ));
    *recording.fail.lock().unwrap() = None;
    update(
        &state,
        &creator,
        &created.channel_id,
        fixture.update(&body, created.version, "Changed"),
    )
    .await
    .unwrap();
    assert_eq!(
        *recording.stages.lock().unwrap(),
        [Requested, BarrierRecorded, ReceiptRecorded]
    );
}

async fn setup(custody: bool) -> (Fixture, ManagementState, serde_json::Value, CreatedChannel) {
    let fixture = Fixture::new(false, custody).await;
    let mut state = fixture.state().await;
    state.native_discord_writes_enabled = true;
    state.native_discord_thread_lifecycle_enabled = true;
    let mut body = fixture.body();
    body["sources"] = serde_json::to_value(&discord().sources).unwrap();
    body["credentials"]["discord_bot_token"] = "fixture-discord".into();
    let created = create(
        &state,
        &owner("alice", false),
        serde_json::from_value(body.clone()).unwrap(),
    )
    .await
    .unwrap();
    (fixture, state, body, created)
}

async fn reserve_update(
    state: &ManagementState,
    created: &CreatedChannel,
    request: &ChannelUpdateRequest,
) -> super::super::mutation::Reservation {
    let current = load(state, &owner("alice", false), &created.channel_id)
        .await
        .unwrap();
    let mut desired = build_update(request, &current.definition, state.write_flags()).unwrap();
    let fingerprint = super::super::mutation::fingerprint(&desired);
    desired.version = current.record.version;
    super::super::mutation::Reservation::acquire(
        &state.records,
        &state.master_keys,
        &current.definition,
        current.record.version,
        super::super::mutation::Intent {
            operation: cmaeg_core::channel::ChannelMutationKind::Update,
            expected_version: created.version,
            fingerprint,
            desired: &desired,
        },
    )
    .await
    .unwrap()
}

fn assert_dispatchable(state: &ManagementState, definition: &ChannelDefinition, version: u64) {
    assert!(!state.sender_stop.is_closing(definition));
    let mut permit = state
        .sender_stop
        .begin_dispatch(definition, version, operation("archive"))
        .unwrap();
    permit.start().unwrap();
    permit.finish_dispatch(&Ok::<_, RestError>(()));
}

#[path = "management_sender_stop_recovery_tests.rs"]
mod recovery_tests;

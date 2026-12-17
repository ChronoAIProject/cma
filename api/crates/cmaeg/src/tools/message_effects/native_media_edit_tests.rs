//! Real tool orchestration against local provider and CAS record boundaries.
use super::*;
use crate::native_media::{
    authority,
    model::{Current, Original},
    store::Store,
};
use cmaeg_core::message::NativeMediaKind;
use std::sync::atomic::Ordering;
#[path = "native_media_decoration_tests.rs"]
mod decoration_tests;
#[path = "native_media_send_tests.rs"]
mod send_tests;

async fn media_app() -> (App, MessageRef) {
    let mut app = App::new().await;
    app.activity.conversation.kind = cmaeg_core::activity::ConversationKind::Group;
    app.event.activity_sha256 = Some(activity_digest(&app.activity));
    app.event.conversation_id = cmaeg_core::ids::ConversationId::derive(
        &app.state.keys,
        &app.event.channel_id,
        app.definition.partition.version,
        &app.event.partition_key,
    );
    app.state.native_media_edits = Some(Arc::new(crate::native_media::Client::new(
        Arc::new(
            crate::telegram::TelegramClient::new("http://127.0.0.1:1", Duration::from_secs(1))
                .unwrap(),
        ),
        app.platform.api.clone(),
        false,
    )));
    {
        let mut m = app.platform.memory.lock().unwrap();
        m.media_patch = true;
        m.message = json!({"id":"800","channel_id":"99","author":{"id":"77","bot":true},"type":0,"content":"original visible text","attachments":[{"id":"900","filename":"report.bin","content_type":"application/octet-stream","size":4,"description":"original alt text"}],"flags":0});
        m.guild = json!({"id":"99","type":0,"guild_id":"88","parent_id":null});
    }
    app.restart().await;
    let channel = app
        .state
        .resolver
        .resolve_current(app.event.channel_id.as_str())
        .await
        .unwrap();
    let snapshot = crate::discord::rest::media_edit::snapshot(
        &app.platform.memory.lock().unwrap().message,
        "77",
        "99",
        "800",
        NativeMediaKind::File,
    )
    .unwrap();
    let observed = now();
    let original = Original {
        event: app.event.clone(),
        activity: app.activity.clone(),
        owner: channel.definition.owner.subject.clone(),
        authority_sha256: authority::custody(&channel, &app.event, &app.activity).unwrap(),
        discord_channel: Some(json!({"id":"99","type":0,"guild_id":"88","parent_id":null})),
        message_id: "800".into(),
        snapshot: snapshot.clone(),
        confirmed_at: observed,
        expires_at: observed + 86_400,
    };
    let store = Store::new(app.state.resolver.record_client(), app.state.keys.clone());
    let digest = store.issue(&original).await.unwrap();
    let current = Current {
        original_sha256: digest,
        revision: 0,
        snapshot,
        last_operation: None,
        status: None,
        expires_at: original.expires_at,
        version: 0,
    };
    let reference = authority::reference(&original, &current, &app.state.keys, None).unwrap();
    (app, reference)
}
async fn edit(app: &App, reference: &MessageRef, key: &str, patch: Value) -> Value {
    value(
        app.effect(
            reference,
            "update",
            key,
            json!({"native_media_update":patch}),
        )
        .send()
        .await
        .unwrap(),
    )
    .await
}
fn next(receipt: &Value) -> MessageRef {
    receipt["message_ref"].as_str().unwrap().parse().unwrap()
}

#[tokio::test]
async fn native_media_description_content_revision_and_durable_replay() {
    let (mut app, reference) = media_app().await;
    let caps = app.caps(&reference).await;
    assert_eq!(caps["media_edit"]["content"], true);
    assert_eq!(caps["delete"], false);
    let first = edit(&app, &reference, "alt", json!({"caption":""})).await;
    assert_eq!(first["delivery"]["outcome"], "confirmed");
    let updated = next(&first);
    let original_expiry = reference
        .open(&app.state.keys)
        .unwrap()
        .payload
        .native_media_edit
        .unwrap()
        .expires_at;
    let a = updated
        .open(&app.state.keys)
        .unwrap()
        .payload
        .native_media_edit
        .unwrap();
    assert_eq!(a.revision, 1);
    assert_eq!(a.expires_at, original_expiry);
    assert_eq!(
        app.platform.memory.lock().unwrap().message["content"],
        "original visible text"
    );
    app.restart().await;
    assert_eq!(
        edit(&app, &reference, "alt", json!({"caption":""})).await,
        first
    );
    let stale = edit(&app, &reference, "new-key", json!({"text":"stale"})).await;
    assert_eq!(stale["delivery"]["outcome"], "rejected");
    assert_eq!(app.platform.memory.lock().unwrap().writes.len(), 1);
    let second = edit(
        &app,
        &updated,
        "content",
        json!({"text":"@everyone updated"}),
    )
    .await;
    assert_eq!(second["delivery"]["outcome"], "confirmed");
    let m = app.platform.memory.lock().unwrap();
    let description: Value = serde_json::from_slice(&m.bodies[0].1).unwrap();
    assert!(description.get("content").is_none());
    assert_eq!(description["attachments"][0]["id"], "900");
    let content: Value = serde_json::from_slice(&m.bodies[1].1).unwrap();
    assert!(content.get("attachments").is_none());
    assert_eq!(
        content["allowed_mentions"],
        json!({"parse":[],"replied_user":false})
    );
}
#[tokio::test]
async fn native_media_replacement_is_one_multipart_patch_with_final_membership() {
    let (app, reference) = media_app().await;
    let patch = json!({"replacement":{"kind":"file","source":{"type":"base64","data":"AQIDBA=="},"filename":"next.bin","mime_type":"application/octet-stream"}});
    let result = edit(&app, &reference, "replace", patch).await;
    assert_eq!(result["delivery"]["outcome"], "confirmed");
    let m = app.platform.memory.lock().unwrap();
    assert_eq!(
        m.writes,
        vec![(Method::PATCH, "/api/v10/channels/99/messages/800".into())]
    );
    assert!(m.bodies[0].0.starts_with("multipart/form-data; boundary="));
    let wire = String::from_utf8_lossy(&m.bodies[0].1);
    assert!(wire.contains("name=\"files[0]\""));
    assert!(wire.contains("name=\"payload_json\""));
    assert!(wire.contains("\"id\":0"));
    assert!(!wire.contains("\"id\":\"900\""));
    assert!(m.bodies[0].1.windows(4).any(|v| v == [1, 2, 3, 4]));
    assert_eq!(
        m.message["attachments"][0]["description"],
        "original alt text"
    );
    assert_eq!(m.message["content"], "original visible text");
}
#[tokio::test]
async fn native_media_unknown_or_post_write_storage_loss_fences_new_keys_after_restart() {
    for storage in [false, true] {
        let (mut app, reference) = media_app().await;
        if storage {
            app.platform.memory.lock().unwrap().fail_receipt = Some(app.backend.fail_put.clone());
        } else {
            app.platform.memory.lock().unwrap().media_wrong_response = true;
        }
        let first = edit(&app, &reference, "first", json!({"caption":"changed"})).await;
        assert_eq!(first["delivery"]["outcome"], "unknown");
        app.backend.fail_put.store(false, Ordering::SeqCst);
        app.platform.memory.lock().unwrap().fail_receipt = None;
        app.platform.memory.lock().unwrap().media_wrong_response = false;
        app.restart().await;
        let replay = edit(&app, &reference, "first", json!({"caption":"changed"})).await;
        assert_eq!(replay["delivery"]["outcome"], "unknown");
        let next = edit(&app, &reference, "different", json!({"caption":"other"})).await;
        assert_eq!(next["delivery"]["outcome"], "unknown");
        assert_eq!(app.platform.memory.lock().unwrap().writes.len(), 1);
    }
}
#[tokio::test]
async fn native_media_final_custody_check_refuses_mutations_during_message_read() {
    for changed in [
        "source",
        "owner",
        "provider",
        "key",
        "native_token",
        "consumer_credential",
    ] {
        let (mut app, reference) = media_app().await;
        let entered = Arc::new(tokio::sync::Semaphore::new(0));
        let release = Arc::new(tokio::sync::Semaphore::new(0));
        app.platform.memory.lock().unwrap().message_gate = Some((entered.clone(), release.clone()));
        let request = app.effect(
            &reference,
            "update",
            "race",
            json!({"native_media_update":{"caption":"changed"}}),
        );
        let update = tokio::spawn(async move { request.send().await.unwrap() });
        tokio::time::timeout(Duration::from_secs(3), entered.acquire())
            .await
            .unwrap()
            .unwrap()
            .forget();
        match changed {
            "source" => app.definition.sources.clear(),
            "owner" => app.definition.owner.subject = "new-owner".into(),
            "provider" => definition_fixture::replace_default_binding(
                &mut app.definition,
                "bnd_changed".parse().unwrap(),
            ),
            "key" => app.definition.secrets.agent_key_hash = format!("sha256:{}", "1".repeat(64)),
            "native_token" => {
                app.definition.secrets.discord_bot_token =
                    Some(cmaeg_core::channel::Secret::new("rotated-fixture-token"))
            }
            _ => definition_fixture::replace_default_credential(
                &mut app.definition,
                Some("changed-provider-fixture"),
            ),
        }
        app.update().await;
        release.add_permits(1);
        assert_eq!(
            value(update.await.unwrap()).await["delivery"]["outcome"],
            "rejected",
            "{changed}"
        );
        assert!(
            app.platform.memory.lock().unwrap().writes.is_empty(),
            "{changed}"
        );
    }
}
#[tokio::test]
async fn native_media_competing_keys_share_the_existing_effect_fence() {
    let (app, reference) = media_app().await;
    let entered = Arc::new(tokio::sync::Semaphore::new(0));
    let release = Arc::new(tokio::sync::Semaphore::new(0));
    app.platform.memory.lock().unwrap().message_gate = Some((entered.clone(), release.clone()));
    let request = app.effect(
        &reference,
        "update",
        "first",
        json!({"native_media_update":{"caption":"changed"}}),
    );
    let pending = tokio::spawn(async move { request.send().await.unwrap() });
    tokio::time::timeout(Duration::from_secs(3), entered.acquire())
        .await
        .unwrap()
        .unwrap()
        .forget();
    let held = mutation::Store::discord(app.state.resolver.record_client(), app.state.keys.clone())
        .acquire(
            mutation::destination("77", "99", "800"),
            &app.definition.owner.subject,
            now() + 86_400,
        )
        .await
        .unwrap();
    assert!(
        held.is_none(),
        "the existing delete/reaction domain is held"
    );
    assert_eq!(
        edit(&app, &reference, "second", json!({"text":"second"})).await["delivery"]["outcome"],
        "unknown"
    );
    release.add_permits(1);
    assert_eq!(
        value(pending.await.unwrap()).await["delivery"]["outcome"],
        "confirmed"
    );
    assert_eq!(app.platform.memory.lock().unwrap().writes.len(), 1);
}
#[tokio::test]
async fn native_media_refuses_old_authority_missing_keys_and_external_attachment_changes() {
    let (app, reference) = media_app().await;
    let mut old = reference.open(&app.state.keys).unwrap().payload;
    old.native_media_edit = None;
    let old = MessageRef::seal(&old, &app.state.keys).unwrap();
    assert_eq!(
        app.effect(
            &old,
            "update",
            "old",
            json!({"native_media_update":{"caption":"x"}})
        )
        .send()
        .await
        .unwrap()
        .status(),
        StatusCode::FORBIDDEN
    );
    let missing = reqwest::Client::new()
        .post(format!(
            "{}/v1/messages/{}/update",
            app.base,
            reference.as_str()
        ))
        .bearer_auth(&app.key)
        .json(&json!({"native_media_update":{"caption":"x"}}))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::BAD_REQUEST);
    app.platform.memory.lock().unwrap().message["attachments"][0]["id"] = "901".into();
    assert_eq!(
        edit(&app, &reference, "changed", json!({"caption":"x"})).await["delivery"]["outcome"],
        "rejected"
    );
    assert!(app.platform.memory.lock().unwrap().writes.is_empty());
}

#[tokio::test]
async fn native_media_named_consumer_scope_never_falls_back_to_default() {
    let (mut app, default_ref) = media_app().await;
    let store = Store::new(app.state.resolver.record_client(), app.state.keys.clone());
    let digest = default_ref
        .open(&app.state.keys)
        .unwrap()
        .payload
        .native_media_edit
        .unwrap()
        .original_sha256;
    let (mut original, _) = store.load(&digest).await.unwrap();
    let id = routing_fixture::REVIEWER;
    let key = routing_fixture::agent_key(id);
    let mut definition = app.definition.to_blob_json();
    definition["routing"] = json!({"version":1,"default_consumer":{"name":"lead"},"consumers":[routing_fixture::consumer(id,"reviewer","cma_codex")],"default_targets":["default"]});
    definition["secrets"]["consumer_keys"] = json!([[id, key]]);
    app.definition = serde_json::from_value(definition).unwrap();
    app.update().await;
    original.event.consumer = Some(cmaeg_core::ids::ConsumerId::parse(id).unwrap());
    let channel = app
        .state
        .resolver
        .resolve_current(app.event.channel_id.as_str())
        .await
        .unwrap();
    original.authority_sha256 =
        authority::custody(&channel, &original.event, &original.activity).unwrap();
    let digest = store.issue(&original).await.unwrap();
    let current = Current {
        original_sha256: digest,
        revision: 0,
        snapshot: original.snapshot.clone(),
        last_operation: None,
        status: None,
        expires_at: original.expires_at,
        version: 0,
    };
    let reference = authority::reference(&original, &current, &app.state.keys, None).unwrap();
    assert_eq!(
        app.effect(
            &reference,
            "update",
            "borrowed",
            json!({"native_media_update":{"caption":"x"}})
        )
        .send()
        .await
        .unwrap()
        .status(),
        StatusCode::FORBIDDEN
    );
    app.key = key;
    assert_eq!(
        edit(&app, &reference, "owned", json!({"caption":"named"})).await["delivery"]["outcome"],
        "confirmed"
    );
    app.definition.routing = None;
    app.definition.secrets.consumer_keys.clear();
    app.update().await;
    assert_eq!(
        app.effect(
            &reference,
            "update",
            "owned",
            json!({"native_media_update":{"caption":"named"}})
        )
        .send()
        .await
        .unwrap()
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(app.platform.memory.lock().unwrap().writes.len(), 1);
}

#[tokio::test]
async fn native_media_key_payload_conflicts_and_explicit_rejections_do_not_resend() {
    let (app, reference) = media_app().await;
    app.platform.memory.lock().unwrap().reject_write = Some((1, StatusCode::BAD_REQUEST));
    let rejected = edit(&app, &reference, "rejected", json!({"caption":"x"})).await;
    assert_eq!(rejected["delivery"]["outcome"], "rejected");
    assert_eq!(
        edit(&app, &reference, "rejected", json!({"caption":"x"})).await,
        rejected
    );
    assert_eq!(
        app.effect(
            &reference,
            "update",
            "rejected",
            json!({"native_media_update":{"caption":"different"}})
        )
        .send()
        .await
        .unwrap()
        .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(app.platform.memory.lock().unwrap().writes.len(), 1);
    app.platform.memory.lock().unwrap().reject_write = None;
    assert_eq!(
        edit(
            &app,
            &reference,
            "next-operation",
            json!({"caption":"accepted"})
        )
        .await["delivery"]["outcome"],
        "confirmed"
    );
    assert_eq!(app.platform.memory.lock().unwrap().writes.len(), 2);
}

#[tokio::test]
async fn explicit_card_attachment_clear_refuses_standalone_media_references_before_native_io() {
    let (app, reference) = media_app().await;
    let response = app
        .effect(
            &reference,
            "update",
            "clear-unsupported",
            json!({
                "text":"Remove files", "clear_native_attachments":true
            }),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    assert!(response
        .json::<Value>()
        .await
        .unwrap()
        .to_string()
        .contains("native_attachment_clear_unsupported"));
    assert!(app.platform.memory.lock().unwrap().writes.is_empty());
}

#[path = "native_telegram_media_edit_tests.rs"]
mod telegram;
use telegram::{answer_telegram, telegram_app, telegram_body};

use super::*;

pub(super) async fn telegram_app() -> (App, MessageRef, crate::telegram::media_fixture::Fixture) {
    let (mut app, _) = media_app().await;
    let platform = crate::telegram::media_fixture::Fixture::new().await;
    app.definition.sources = vec![Source::Telegram {
        topic_lifecycle: false,
        topic_creation: false,
        message_events: false,
        channel_posts: false,
        member_join_chat_ids: Vec::new(),
        bot_username: None,
        bot_id: "77".into(),
        admission: AdmissionPolicy::All {},
    }];
    app.definition.secrets.telegram_bot_token = Some(cmaeg_core::channel::Secret::new(format!(
        "77:{}",
        uuid::Uuid::new_v4().simple()
    )));
    app.definition.secrets.telegram_webhook_secret = Some(cmaeg_core::channel::Secret::new(
        uuid::Uuid::new_v4().simple().to_string(),
    ));
    app.activity.source = SourceKind::Telegram {
        platform: cmaeg_core::channel::Platform::Telegram,
        bot_id: "77".into(),
    };
    app.activity.actor.id = "42".into();
    app.activity.conversation.id = "-42".into();
    app.activity.conversation.thread_id = Some("7".into());
    app.activity.event_id = "telegram:77:700".parse().unwrap();
    app.event.event_id = app.activity.event_id.clone();
    app.event.reply = ReplyAddress::Telegram {
        bot_id: "77".into(),
        chat_id: "-42".into(),
        thread_id: Some("7".into()),
        message_id: "700".into(),
    };
    app.event.telegram_admission = Some(cmaeg_core::seal::TelegramAdmissionProof {
        actor_id: "42".into(),
        actor_kind: cmaeg_core::activity::ActorKind::Human,
        conversation_kind: cmaeg_core::activity::ConversationKind::Group,
        mentioned: Some(true),
        replied_to_bot: Some(false),
    });
    app.event.activity_sha256 = Some(activity_digest(&app.activity));
    app.event.conversation_id = cmaeg_core::ids::ConversationId::derive(
        &app.state.keys,
        &app.event.channel_id,
        app.definition.partition.version,
        &app.event.partition_key,
    );
    app.state.native_media_edits = Some(Arc::new(crate::native_media::Client::new(
        Arc::new(platform.api.clone()),
        app.platform.api.clone(),
        false,
    )));
    app.update().await;
    app.restart().await;
    let channel = app
        .state
        .resolver
        .resolve_current(app.event.channel_id.as_str())
        .await
        .unwrap();
    let body = telegram_body("old caption");
    let snapshot = crate::telegram::media_edit::snapshot(
        &body,
        "77",
        "-42",
        Some("7"),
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
        discord_channel: None,
        message_id: "800".into(),
        snapshot: snapshot.clone(),
        confirmed_at: observed,
        expires_at: observed + 86_400,
    };
    let digest = Store::new(app.state.resolver.record_client(), app.state.keys.clone())
        .issue(&original)
        .await
        .unwrap();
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
    (app, reference, platform)
}
pub(super) fn telegram_body(caption: &str) -> Value {
    json!({"message_id":800,"chat":{"id":-42},"message_thread_id":7,"from":{"id":77,"is_bot":true},"caption":caption,
        "document":{"file_id":"locator","file_unique_id":"stable","file_name":"report.bin","mime_type":"application/octet-stream","file_size":4}})
}
pub(super) fn answer_telegram(platform: &crate::telegram::media_fixture::Fixture, body: Value) {
    use crate::telegram::media_fixture::Answer;
    platform.answer(Answer::json(
        StatusCode::OK,
        json!({"ok":true,"result":{"id":77,"is_bot":true,"first_name":"Fixture"}}),
    ));
    platform.answer(Answer::json(
        StatusCode::OK,
        json!({"ok":true,"result":body}),
    ));
}
#[tokio::test]
async fn native_telegram_media_caption_and_same_kind_replacement_keep_topic_and_fixed_expiry() {
    let (app, reference, platform) = telegram_app().await;
    answer_telegram(&platform, telegram_body(""));
    let caption = edit(&app, &reference, "caption", json!({"caption":""})).await;
    assert_eq!(caption["delivery"]["outcome"], "confirmed");
    assert_eq!(
        edit(&app, &reference, "caption", json!({"caption":""})).await,
        caption
    );
    assert_eq!(platform.calls().len(), 2);
    answer_telegram(&platform, telegram_body(""));
    let replacement=edit(&app,&next(&caption),"replacement",json!({"replacement":{"kind":"file","source":{"type":"base64","data":"AQIDBA=="},"filename":"report.bin","mime_type":"application/octet-stream"}})).await;
    assert_eq!(replacement["delivery"]["outcome"], "confirmed");
    let a = next(&replacement)
        .open(&app.state.keys)
        .unwrap()
        .payload
        .native_media_edit
        .unwrap();
    assert_eq!(a.revision, 2);
    assert_eq!(
        a.expires_at,
        reference
            .open(&app.state.keys)
            .unwrap()
            .payload
            .native_media_edit
            .unwrap()
            .expires_at
    );
    let calls = platform.calls();
    assert_eq!(calls.len(), 4);
    assert!(calls[1].path.ends_with("/editMessageCaption"));
    assert!(calls[3].path.ends_with("/editMessageMedia"));
    assert!(!String::from_utf8_lossy(&calls[3].body).contains("message_thread_id"));
}
#[tokio::test]
async fn native_telegram_media_changed_file_on_caption_edit_stays_unknown_across_restart() {
    let (mut app, reference, platform) = telegram_app().await;
    let mut body = telegram_body("changed");
    body["document"]["file_unique_id"] = "external_file".into();
    answer_telegram(&platform, body);
    assert_eq!(
        edit(&app, &reference, "caption", json!({"caption":"changed"})).await["delivery"]
            ["outcome"],
        "unknown"
    );
    app.restart().await;
    assert_eq!(
        edit(&app, &reference, "new-key", json!({"caption":"another"})).await["delivery"]
            ["outcome"],
        "unknown"
    );
    assert_eq!(platform.calls().len(), 2);
}
#[tokio::test]
async fn native_telegram_media_rejects_visible_text_before_provider_reads() {
    let (app, reference, platform) = telegram_app().await;
    let response = app
        .effect(
            &reference,
            "update",
            "text",
            json!({"native_media_update":{"text":"unsupported"}}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(platform.calls().is_empty());
}

#[tokio::test]
async fn native_telegram_media_same_bot_token_rotation_requires_fresh_identity_but_keeps_authority()
{
    let (mut app, reference, platform) = telegram_app().await;
    app.definition.secrets.telegram_bot_token = Some(cmaeg_core::channel::Secret::new(format!(
        "77:{}",
        uuid::Uuid::new_v4().simple()
    )));
    app.update().await;
    answer_telegram(&platform, telegram_body("rotated"));
    let receipt = edit(&app, &reference, "rotated", json!({"caption":"rotated"})).await;
    assert_eq!(receipt["delivery"]["outcome"], "confirmed");
    assert_eq!(platform.calls().len(), 2);
    assert!(platform.calls()[0].path.ends_with("/getMe"));
    let original = reference
        .open(&app.state.keys)
        .unwrap()
        .payload
        .native_media_edit
        .unwrap();
    let updated = next(&receipt)
        .open(&app.state.keys)
        .unwrap()
        .payload
        .native_media_edit
        .unwrap();
    assert_eq!(updated.expires_at, original.expires_at);
    assert_eq!(updated.revision, original.revision + 1);
}

#[tokio::test]
async fn telegram_topic_enrollment_keeps_legacy_media_edits_and_exact_effect_custody() {
    let (mut app, reference, platform) = telegram_app().await;
    assert!(app.definition.routing.is_none());
    let channel = app
        .state
        .resolver
        .resolve_current(app.event.channel_id.as_str())
        .await
        .unwrap();
    let mut base = reference.open(&app.state.keys).unwrap().payload;
    base.native_media_edit = None;
    let base = MessageRef::seal(&base, &app.state.keys).unwrap();
    let effect = crate::tools::message_effects::authority::enrich(
        &base,
        &app.event,
        &channel,
        &app.state.keys,
        now(),
        false,
    )
    .unwrap()
    .open(&app.state.keys)
    .unwrap()
    .payload;
    let media = reference.open(&app.state.keys).unwrap().payload;
    let original = Store::new(app.state.resolver.record_client(), app.state.keys.clone())
        .load(&media.native_media_edit.as_ref().unwrap().original_sha256)
        .await
        .unwrap()
        .0;
    let caller = crate::auth::AgentCaller {
        key_hash: *channel.consumer_key_hash(None).unwrap(),
    };
    let mut enrolled = app.definition.clone();
    enrolled.routing = Some(crate::telegram::messaging_compat::default_routing());
    let Source::Telegram {
        topic_lifecycle, ..
    } = &mut enrolled.sources[0]
    else {
        panic!()
    };
    *topic_lifecycle = true;
    for defect in [
        "none",
        "name",
        "consumers",
        "targets",
        "rules",
        "publish",
        "non_human",
        "reply",
        "addressing",
        "provider",
        "key",
        "credential",
        "source",
    ] {
        app.definition = enrolled.clone();
        let routing = app.definition.routing.as_mut().unwrap();
        match defect {
            "none" => (),
            "name" => {
                routing.default_consumer.name = serde_json::from_value(json!("renamed")).unwrap()
            }
            "consumers" => {
                routing.consumers = crate::channels::routing_fixture::definition(
                    crate::channels::routing_fixture::routed(),
                )
                .routing
                .unwrap()
                .consumers
            }
            "targets" => routing.default_targets.clear(),
            "rules" => {
                routing.rules = serde_json::from_value(
                    json!([{"id":"rul_000000000001","when":{},"targets":["default"]}]),
                )
                .unwrap()
            }
            "publish" => routing.default_consumer.publish.enabled = true,
            "non_human" => routing.default_consumer.non_human = Some(false),
            "reply" => routing.default_consumer.reply.auto_final = Some(false),
            "addressing" => routing.addressing.mentions = !routing.addressing.mentions,
            "provider" => definition_fixture::replace_default_binding(
                &mut app.definition,
                "binding-changed".parse().unwrap(),
            ),
            "key" => definition_fixture::replace_default_agent_key(
                &mut app.definition,
                "nyxid_ag_changed-fixture",
            ),
            "credential" => definition_fixture::replace_default_credential(
                &mut app.definition,
                Some("changed-fixture"),
            ),
            "source" => app.definition.sources.clear(),
            _ => unreachable!(),
        }
        // Replace the encrypted definition exactly, including intentionally invalid routing,
        // to prove retained readers cannot broaden the fallback.
        app.backend.seed(
            app.definition.record_id.as_str(),
            &app.definition.owner.subject,
            seal_blob(
                &app.state.keys,
                &serde_json::to_vec(&app.definition.to_blob_json()).unwrap(),
            )
            .unwrap(),
        );
        let current = app
            .state
            .resolver
            .resolve_current(app.event.channel_id.as_str())
            .await;
        if defect == "none" {
            let current = current.unwrap();
            authority::check(&current, &media, &original, caller).unwrap();
            crate::tools::message_effects::authority::check(&effect, &current, caller, now())
                .unwrap();
        } else if let Ok(current) = current {
            assert!(
                authority::check(&current, &media, &original, caller).is_err(),
                "{defect}"
            );
            // Legacy sent effects did not bind provider credentials, but media custody does.
            if defect != "credential" {
                assert!(
                    crate::tools::message_effects::authority::check(
                        &effect,
                        &current,
                        caller,
                        now()
                    )
                    .is_err(),
                    "{defect}"
                );
            }
        }
    }
    app.definition = enrolled;
    app.backend.seed(
        app.definition.record_id.as_str(),
        &app.definition.owner.subject,
        seal_blob(
            &app.state.keys,
            &serde_json::to_vec(&app.definition.to_blob_json()).unwrap(),
        )
        .unwrap(),
    );
    answer_telegram(&platform, telegram_body("after enrollment"));
    let first = edit(
        &app,
        &reference,
        "topic-enrollment",
        json!({"caption":"after enrollment"}),
    )
    .await;
    assert_eq!(first["delivery"]["outcome"], "confirmed");
    let Source::Telegram {
        topic_lifecycle, ..
    } = &mut app.definition.sources[0]
    else {
        panic!()
    };
    *topic_lifecycle = false;
    app.backend.seed(
        app.definition.record_id.as_str(),
        &app.definition.owner.subject,
        seal_blob(
            &app.state.keys,
            &serde_json::to_vec(&app.definition.to_blob_json()).unwrap(),
        )
        .unwrap(),
    );
    answer_telegram(&platform, telegram_body("after opt-out"));
    assert_eq!(
        edit(
            &app,
            &next(&first),
            "topic-opt-out",
            json!({"caption":"after opt-out"})
        )
        .await["delivery"]["outcome"],
        "confirmed"
    );
    assert_eq!(platform.calls().len(), 4);
}

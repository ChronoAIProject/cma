use super::{check, definition, legacy, WriteFlags};
use cmaeg_core::{
    channel::{ChannelDefinition, Extensions, Secret},
    ValidationError,
};
use serde_json::json;

#[test]
fn native_threads_require_writes_flag_but_retained_contracts_and_removal_keep_working() {
    let mut value = serde_json::to_value(legacy()).unwrap();
    value["secrets"]["agent_key_hash"] =
        crate::channels::definition::hash_secret("thread-policy-fixture").into();
    value["sources"][0]["bot_id"] = json!("ou_receiver");
    let base: ChannelDefinition = serde_json::from_value(value.clone()).unwrap();
    value["reply"]["thread_contract"] = json!({"version":1,"follow_chat_ids":["oc_follow"]});
    let opted: ChannelDefinition = serde_json::from_value(value).unwrap();
    opted.validate().unwrap();
    let refused = Err(ValidationError::new(
        "/reply/thread_contract",
        "thread_contract_writes_disabled",
    ));
    assert_eq!(check(None, &opted, WriteFlags::default()), refused);
    assert_eq!(check(Some(&base), &opted, WriteFlags::default()), refused);
    check(
        None,
        &opted,
        WriteFlags {
            thread_contract: true,
            ..Default::default()
        },
    )
    .unwrap();
    let mut renamed = opted.clone();
    renamed.name = "renamed".into();
    check(Some(&opted), &renamed, WriteFlags::default()).unwrap();
    check(Some(&opted), &base, WriteFlags::default()).unwrap();
    let mut changed = opted.clone();
    changed
        .reply
        .thread_contract
        .as_mut()
        .unwrap()
        .follow_chat_ids
        .push("oc_new".into());
    assert_eq!(
        check(Some(&opted), &changed, WriteFlags::default()),
        refused
    );
    assert!(!Extensions::of(&opted).legacy_compatible());
}

#[test]
fn native_thread_history_requires_its_gate_but_retention_and_removal_are_allowed() {
    let mut next = definition(
        json!([{"type":"discord","bot_id":"77","intents":37377,"admission":{"type":"all"},"thread_history":true}]),
    );
    next.secrets.discord_bot_token = Some(Secret::new("history-gate-fixture"));
    let flags = WriteFlags {
        native_discord: true,
        ..Default::default()
    };
    let error = check(None, &next, flags).unwrap_err();
    assert_eq!(
        error,
        ValidationError::new(
            "/sources/0/thread_history",
            "discord_thread_history_disabled"
        )
    );
    check(
        None,
        &next,
        WriteFlags {
            discord_thread_history: true,
            ..flags
        },
    )
    .unwrap();
    let mut renamed = next.clone();
    renamed.name = "rename".into();
    check(Some(&next), &renamed, flags).unwrap();
    let cmaeg_core::channel::Source::Discord { thread_history, .. } = &mut renamed.sources[0]
    else {
        panic!()
    };
    *thread_history = false;
    check(Some(&next), &renamed, flags).unwrap();
    assert!(serde_json::to_value(&renamed.sources[0])
        .unwrap()
        .get("thread_history")
        .is_none());
}

#[test]
fn native_thread_lifecycle_is_independent_consent_and_retained_settings_can_be_removed() {
    let mut next = definition(
        json!([{"type":"discord","bot_id":"77","intents":37377,"admission":{"type":"all"},"thread_lifecycle":true}]),
    );
    next.secrets.discord_bot_token = Some(Secret::new("lifecycle-gate-fixture"));
    let flags = WriteFlags {
        native_discord: true,
        discord_thread_history: true,
        ..Default::default()
    };
    assert_eq!(
        check(None, &next, flags).unwrap_err(),
        ValidationError::new(
            "/sources/0/thread_lifecycle",
            "discord_thread_lifecycle_disabled"
        )
    );
    check(
        None,
        &next,
        WriteFlags {
            discord_thread_lifecycle: true,
            ..flags
        },
    )
    .unwrap();
    check(Some(&next), &next, flags).unwrap();
    let mut removed = next.clone();
    let cmaeg_core::channel::Source::Discord {
        thread_lifecycle, ..
    } = &mut removed.sources[0]
    else {
        panic!()
    };
    *thread_lifecycle = false;
    check(Some(&next), &removed, flags).unwrap();
    assert!(serde_json::to_value(&removed.sources[0])
        .unwrap()
        .get("thread_lifecycle")
        .is_none());
}

#[test]
fn telegram_topic_lifecycle_consent_is_independent_and_removable() {
    let mut next = definition(
        json!([{"type":"telegram","bot_id":"77","admission":{"type":"all"},"topic_lifecycle":true}]),
    );
    next.secrets.telegram_bot_token = Some(cmaeg_core::channel::Secret::new("77:fixture"));
    next.secrets.telegram_webhook_secret =
        Some(cmaeg_core::channel::Secret::new("fixture-webhook"));
    let flags = WriteFlags {
        telegram_message_events: true,
        ..Default::default()
    };
    assert_eq!(
        check(None, &next, flags).unwrap_err(),
        ValidationError::new(
            "/sources/0/topic_lifecycle",
            "native_telegram_topic_lifecycle_disabled"
        )
    );
    check(
        None,
        &next,
        WriteFlags {
            telegram_topic_lifecycle: true,
            ..flags
        },
    )
    .unwrap();
    check(Some(&next), &next, flags).unwrap();
    let prior = next.clone();
    let cmaeg_core::channel::Source::Telegram {
        topic_lifecycle, ..
    } = &mut next.sources[0]
    else {
        panic!()
    };
    *topic_lifecycle = false;
    check(Some(&prior), &next, flags).unwrap();
    assert!(serde_json::to_value(&next.sources[0])
        .unwrap()
        .get("topic_lifecycle")
        .is_none());
    let prior = next.clone();
    let cmaeg_core::channel::Source::Telegram {
        topic_lifecycle,
        message_events,
        ..
    } = &mut next.sources[0]
    else {
        panic!()
    };
    *topic_lifecycle = true;
    *message_events = true;
    let flags = WriteFlags {
        telegram_topic_lifecycle: true,
        ..Default::default()
    };
    assert_eq!(
        check(Some(&prior), &next, flags).unwrap_err().pointer,
        "/sources/0/message_events"
    );
}

//! Channel write gate coverage over constructed definitions.
use super::{check, WriteFlags};
use cmaeg_core::{
    channel::{ChannelDefinition, Extensions, Secret},
    profile::EventWorkerProfile,
    ValidationError,
};
use serde_json::{json, Value};

fn relay(platform: &str, route: &str) -> Value {
    json!({"type":"nyxid_relay","issuer":"https://nyx.example",
        "jwks_url":"https://nyx.example/.well-known/jwks.json","key_id":"key-1",
        "route_ids":[route],"platform":platform,"admission":{"type":"all"}})
}

fn definition(sources: Value) -> ChannelDefinition {
    let mut value: Value = serde_json::from_str(include_str!(
        "../../../cmaeg-core/tests/fixtures/channel.json"
    ))
    .unwrap();
    value["sources"] = sources;
    value["partition"]["key"] = "conversation_and_sender".into();
    value["secrets"]["channel_key"] = "gate-channel-key".into();
    let profile: EventWorkerProfile = serde_json::from_value(value["profile"].clone()).unwrap();
    value["profile_digest"] = profile.digest().into();
    serde_json::from_value(value).unwrap()
}

fn legacy() -> ChannelDefinition {
    definition(json!([relay("lark", "route-lark")]))
}

fn extended() -> ChannelDefinition {
    definition(json!([
        relay("lark", "route-lark"),
        relay("feishu", "route-feishu")
    ]))
}

#[test]
fn extended_sources_and_custom_partition_are_admitted_on_create_and_update() {
    let current = legacy();
    let mut next = extended();
    next.partition.custom_key = Some(cmaeg_core::channel::PartitionKey::EventSubject);
    next.validate().unwrap();
    assert!(next.validate_legacy().is_err());
    check(None, &next, WriteFlags::default()).unwrap();
    check(Some(&current), &next, WriteFlags::default()).unwrap();
    check(Some(&next), &current, WriteFlags::default()).unwrap();
}

#[test]
fn consumer_routing_is_admitted_on_create_and_can_be_reduced() {
    use crate::channels::routing_fixture;
    let next = routing_fixture::definition(routing_fixture::routed());
    next.validate().unwrap();
    check(None, &next, WriteFlags::default()).unwrap();
    let mut unrouted = next.clone();
    unrouted.routing = None;
    unrouted.secrets.consumer_keys.clear();
    check(Some(&unrouted), &next, WriteFlags::default()).unwrap();
    check(Some(&next), &unrouted, WriteFlags::default()).unwrap();
}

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
fn verified_relay_mode_requires_its_own_writes_and_retains_exact_existing_sources() {
    for platform in ["discord", "whatsapp"] {
        let mut raw = relay(platform, "retained-route");
        raw["verify_raw_event"] = true.into();
        let opted = definition(json!([raw]));
        opted.validate().unwrap();
        opted.validate_legacy_sources_and_partition().unwrap();
        assert!(Extensions::of(&opted).sources);
        assert!(!Extensions::of(&opted).legacy_compatible());
        let refused = Err(ValidationError::new(
            "/sources/0/verify_raw_event",
            "relay_raw_verification_writes_disabled",
        ));
        assert_eq!(check(None, &opted, WriteFlags::default()), refused);
        assert_eq!(
            check(Some(&legacy()), &opted, WriteFlags::default()),
            refused
        );
        assert_eq!(
            check(
                None,
                &opted,
                WriteFlags {
                    ..Default::default()
                }
            ),
            refused
        );
        check(
            None,
            &opted,
            WriteFlags {
                relay_raw_verification: true,
                ..Default::default()
            },
        )
        .unwrap();
        let mut renamed = opted.clone();
        renamed.name = "renamed without changing verification".into();
        check(Some(&opted), &renamed, WriteFlags::default()).unwrap();
        let mut changed = opted.clone();
        if let cmaeg_core::channel::Source::NyxidRelay { route_ids, .. } = &mut changed.sources[0] {
            route_ids.push("new-route".into());
        }
        assert_eq!(
            check(Some(&opted), &changed, WriteFlags::default()),
            refused
        );
        let mut rotated = opted.clone();
        rotated.secrets.channel_key = Some(Secret::new("rotated-test-credential"));
        assert_eq!(
            check(Some(&opted), &rotated, WriteFlags::default()),
            refused
        );
        // An explicit owner-selected return to a retained legacy policy is
        // allowed; the automatic rollback audit never makes this decision.
        let mut legacy_source = relay(platform, "retained-route");
        legacy_source["trust_normalized"] = true.into();
        let restored = definition(json!([legacy_source]));
        assert!(Extensions::of(&restored).legacy_compatible());
        check(Some(&opted), &restored, WriteFlags::default()).unwrap();
    }
}

#[test]
fn lark_resources_require_own_gate_and_carry_or_remove_without_reauthoring() {
    let base = legacy();
    let mut raw = base.to_blob_json();
    raw["sources"][0]["bot_id"] = json!("ou_receiver");
    raw["sources"][0]["lark_resources"] = json!({"user_service_id":"connection-one","catalog_service_id":"catalog-one","app_id":"cli_source"});
    let opted: ChannelDefinition = serde_json::from_value(raw).unwrap();
    opted.validate().unwrap();
    let disabled = Err(ValidationError::new(
        "/sources/0/lark_resources",
        "lark_resource_writes_disabled",
    ));
    assert_eq!(check(None, &opted, WriteFlags::default()), disabled);
    assert_eq!(
        check(
            Some(&base),
            &opted,
            WriteFlags {
                ..Default::default()
            }
        ),
        disabled
    );
    check(
        None,
        &opted,
        WriteFlags {
            lark_resources: true,
            ..Default::default()
        },
    )
    .unwrap();
    let mut renamed = opted.clone();
    renamed.name = "Unrelated edit".into();
    check(Some(&opted), &renamed, WriteFlags::default()).unwrap();
    check(Some(&opted), &base, WriteFlags::default()).unwrap();
    let mut changed = opted.clone();
    if let cmaeg_core::channel::Source::NyxidRelay {
        lark_resources: Some(binding),
        ..
    } = &mut changed.sources[0]
    {
        binding.user_service_id = "connection-two".into();
    }
    assert_eq!(
        check(Some(&opted), &changed, WriteFlags::default()),
        disabled
    );
    assert!(!Extensions::of(&opted).legacy_compatible());
}

#[test]
fn lark_binding_requires_independent_bot_pin_regional_raw_source_and_credential() {
    let mut raw = legacy().to_blob_json();
    raw["sources"][0]["bot_id"] = json!("ou_receiver");
    raw["sources"][0]["lark_resources"] = json!({"user_service_id":"connection-one","catalog_service_id":"catalog-one","app_id":"cli_source"});
    for (pointer, value) in [
        ("/sources/0/bot_id", Value::Null),
        ("/sources/0/bot_id", json!("cli_wrong_kind")),
        ("/sources/0/platform", json!("telegram")),
        ("/sources/0/trust_normalized", json!(true)),
        ("/sources/0/lark_resources/app_id", json!("ou_wrong_kind")),
        (
            "/sources/0/lark_resources/user_service_id",
            json!("../other"),
        ),
        (
            "/sources/0/lark_resources/catalog_service_id",
            json!("other?connection=1"),
        ),
        ("/secrets/channel_key", Value::Null),
    ] {
        let mut invalid = raw.clone();
        if pointer == "/sources/0/trust_normalized" {
            invalid["sources"][0]["trust_normalized"] = value;
        } else {
            *invalid.pointer_mut(pointer).unwrap() = value;
        }
        let definition: ChannelDefinition = serde_json::from_value(invalid).unwrap();
        assert!(definition.validate().is_err(), "{pointer}");
    }
    // Existing sources still omit the opt-in rather than publishing a new null property.
    assert!(serde_json::to_value(legacy()).unwrap()["sources"][0]
        .get("lark_resources")
        .is_none());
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

#[path = "write_gate_whatsapp_groups_tests.rs"]
mod whatsapp_groups;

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

#[path = "write_gate_history_tests.rs"]
mod conversation_history;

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

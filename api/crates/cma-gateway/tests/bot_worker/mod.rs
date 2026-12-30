use cma_gateway::bot_worker::{channel_uses_credentials, BotWorker};
use layer2_core::bots::{test_support as tests, *};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};
mod connections;
mod disabled_rotation;
mod effect_custody;
mod effect_store_failures;
#[path = "../../src/bot_worker/execution_tests/fixture.rs"]
mod fixture;
use fixture::Fixture;

#[test]
fn channel_credential_readback_requires_exact_retained_fields() {
    let mut observed = BotChannelObservation {
        channel: BotChannel {
            channel_id: "channel".into(),
            record_id: "record".into(),
            version: 7,
            binding_id: "binding".into(),
            level: "l2".into(),
            callback_url: "https://gateway.example/callback".into(),
            event_url: "https://gateway.example/events".into(),
        },
        agent_key_hash: String::new(),
        route_key_id: String::new(),
        route_ids: vec!["unrelated-route".into()],
    };
    for (agent, route, observed_agent, observed_route, expected) in [
        (Some("agent"), Some("route"), "agent", "route", true),
        (Some("agent"), Some("route"), "Agent", "route", false),
        (Some("agent"), Some("route"), "agent", "route ", false),
        (Some("agent"), Some("route"), "agent", "", false),
        (Some("agent"), None, "agent", "", true),
        (Some("agent"), Some(""), "agent", "", true),
        (Some("agent"), None, "agent", "route", false),
        (None, None, "", "", false),
        (Some(""), None, "", "", true),
    ] {
        observed.agent_key_hash = observed_agent.into();
        observed.route_key_id = observed_route.into();
        let retained = BotCredentialSet {
            agent_key_id: Some("unrelated-agent-id".into()),
            agent_key_hash: agent.map(str::to_owned),
            route_key_id: route.map(str::to_owned),
            route_key_hash: Some("unrelated-route-hash".into()),
            expires_at: Some("2030-01-01T00:00:00Z".into()),
        };
        assert_eq!(channel_uses_credentials(&observed, &retained), expected);
    }
}

#[tokio::test]
async fn disable_refuses_changed_channel_credentials_before_configuring() {
    for wrong_agent in [true, false] {
        let f = Fixture::new().await;
        f.worker.run(&f.bot_id).await.unwrap();
        let retained = f.bot().await.resources.credentials;
        f.request_operation(BotOperation::Disable).await;
        {
            let mut remote = f.provider.0.lock().unwrap();
            let observed = remote.channel.as_mut().unwrap();
            if wrong_agent {
                observed.agent_key_hash = "other-agent".into();
            } else {
                observed.route_key_id = "other-route".into();
            }
            remote.calls.clear();
        }

        assert_eq!(f.worker.run(&f.bot_id).await, Err(BotError::Unavailable));

        let bot = f.bot().await;
        assert_eq!(bot.state, BotState::Active);
        assert_eq!(bot.resources.credentials, retained);
        let work = bot.work.unwrap();
        assert_eq!(work.operation, BotOperation::Disable);
        assert_eq!(work.step, "dependency_retry");
        assert!(work.effect.is_none());
        let remote = f.provider.0.lock().unwrap();
        assert!(remote.enabled);
        assert_eq!(remote.calls, ["channel"]);
    }
}

#[tokio::test]
async fn scheduled_rotation_includes_the_three_day_boundary_and_requires_expiry() {
    let f = Fixture::new().await;
    f.worker.run_due(&f.bot_id).await.unwrap();
    let mut bot = f.bot().await;
    let now = SystemTime::now();
    for expiry in [
        None,
        Some("invalid-timestamp".to_owned()),
        Some(layer2_core::rfc3339_at(
            now + Duration::from_secs(3 * 86_400 + 60),
        )),
    ] {
        let revision = bot.revision;
        bot.revision += 1;
        bot.resources.credentials.expires_at = expiry;
        f.store.replace(revision, &bot).await.unwrap();
        f.provider.0.lock().unwrap().calls.clear();
        f.worker.run_due(&f.bot_id).await.unwrap();
        assert!(f.provider.0.lock().unwrap().calls.is_empty());
        assert_eq!(f.bot().await, bot);
    }
    let revision = bot.revision;
    bot.revision += 1;
    bot.resources.credentials.expires_at = Some(layer2_core::rfc3339_at(
        now + Duration::from_secs(3 * 86_400),
    ));
    f.store.replace(revision, &bot).await.unwrap();
    f.worker.run_due(&f.bot_id).await.unwrap();
    let renewed = f.bot().await;
    assert_eq!(renewed.generation, bot.generation + 1);
    assert_eq!(renewed.state, BotState::Active);
    assert!(renewed.work.is_none());
    assert!(f
        .provider
        .0
        .lock()
        .unwrap()
        .calls
        .iter()
        .any(|call| call == "mint_agent"));
}

#[tokio::test]
async fn minted_credentials_retain_the_first_expiring_key() {
    for (agent, route, expected) in [
        (
            "2030-01-01T00:00:01Z",
            "2030-01-01T00:00:00Z",
            "2030-01-01T00:00:00Z",
        ),
        (
            "2030-01-01T00:00:00Z",
            "2030-01-01T00:00:01Z",
            "2030-01-01T00:00:00Z",
        ),
        (
            "2030-01-01T00:00:00Z",
            "2030-01-01T00:00:00Z",
            "2030-01-01T00:00:00Z",
        ),
    ] {
        let f = Fixture::new().await;
        f.provider.0.lock().unwrap().key_expiries = Some((agent.into(), route.into()));
        f.worker.run(&f.bot_id).await.unwrap();
        let bot = f.bot().await;
        assert_eq!(bot.state, BotState::Active);
        assert_eq!(
            bot.resources.credentials.expires_at.as_deref(),
            Some(expected)
        );
    }
}

#[tokio::test]
async fn creation_refuses_foreign_channel_and_unrequested_attached_routes() {
    for (record, route) in [(Some("other-record"), None), (None, Some("other-route"))] {
        let f = Fixture::new().await;
        {
            let mut remote = f.provider.0.lock().unwrap();
            remote.returned_record_id = record.map(str::to_owned);
            remote.extra_attached_route = route.map(str::to_owned);
        }
        assert_eq!(f.worker.run(&f.bot_id).await, Err(BotError::Unavailable));
        let bot = f.bot().await;
        assert!(matches!(bot.state, BotState::Failed { .. }));
        let work = bot.work.unwrap();
        assert_eq!(work.operation, BotOperation::Cleanup);
        assert_eq!(work.step, "cleanup_pending");
        let remote = f.provider.0.lock().unwrap();
        assert_eq!(
            remote.calls.iter().any(|call| call == "set_callback"),
            record.is_none()
        );
        assert_eq!(
            remote.calls.iter().any(|call| call == "configure_enabled"),
            route.is_some()
        );
    }
}

#[tokio::test]
async fn scheduled_renewal_preserves_disabled_state_and_does_not_rotate_fresh_keys() {
    let f = Fixture::new().await;
    f.worker.run_due(&f.bot_id).await.unwrap();
    let initial = f.bot().await;
    f.worker.run_due(&f.bot_id).await.unwrap();
    assert_eq!(f.bot().await, initial);
    f.request_operation(BotOperation::Disable).await;
    f.worker.run_due(&f.bot_id).await.unwrap();
    f.renewal_due().await;
    f.worker.run_due(&f.bot_id).await.unwrap();
    let renewed = f.bot().await;
    assert_eq!(renewed.state, BotState::Disabled);
    assert_ne!(renewed.resources.credentials, initial.resources.credentials);
    assert_eq!(
        renewed.resources.channel.as_ref().unwrap().channel_id,
        initial.resources.channel.as_ref().unwrap().channel_id
    );
    assert_eq!(f.provider.0.lock().unwrap().keys.len(), 3);
    f.worker.run_due(&f.bot_id).await.unwrap();
    assert_eq!(f.bot().await, renewed);
}

#[tokio::test]
async fn create_policy_rotation_and_delete_follow_external_resource_order() {
    let f = Fixture::new().await;
    f.worker.run(&f.bot_id).await.unwrap();
    let active = f.bot().await;
    assert_eq!(active.state, BotState::Active);
    assert!(active.work.is_none());
    assert_eq!(
        f.provider.0.lock().unwrap().calls,
        [
            "verify",
            "mint_agent",
            "mint_route",
            "create_channel",
            "set_callback",
            "create_route",
            "configure_enabled"
        ]
    );
    f.request_operation(BotOperation::Disable).await;
    f.worker.run(&f.bot_id).await.unwrap();
    assert_eq!(f.bot().await.state, BotState::Disabled);
    f.request_operation(BotOperation::Rotate).await;
    f.worker.run(&f.bot_id).await.unwrap();
    let rotated = f.bot().await;
    assert_eq!(rotated.state, BotState::Disabled);
    assert_ne!(rotated.resources.credentials, active.resources.credentials);
    assert_eq!(f.provider.0.lock().unwrap().keys.len(), 3);
    f.request_operation(BotOperation::Enable).await;
    f.worker.run(&f.bot_id).await.unwrap();
    assert_eq!(f.provider.0.lock().unwrap().keys.len(), 2);
    f.request_operation(BotOperation::Delete).await;
    f.worker.run(&f.bot_id).await.unwrap();
    assert_eq!(f.bot().await.state, BotState::Deleted);
    let remote = f.provider.0.lock().unwrap();
    assert!(remote.keys.is_empty() && remote.channel.is_none() && remote.route.is_none());
}

#[tokio::test]
async fn every_creation_boundary_recovers_unknown_effects_before_finishing_failure() {
    for step in [
        "verify",
        "mint_agent",
        "mint_route",
        "create_channel",
        "set_callback",
        "create_route",
        "configure_enabled",
    ] {
        for after in [false, true] {
            if step == "verify" && after {
                continue;
            }
            let f = Fixture::new().await;
            f.fail(step, after);
            assert_eq!(
                f.worker.run(&f.bot_id).await,
                Err(BotError::Unavailable),
                "{step} {after}"
            );
            let failed = f.bot().await;
            assert!(matches!(failed.state, BotState::Failed { .. }));
            assert_eq!(failed.work.unwrap().operation, BotOperation::Cleanup);
            f.ready().await;
            f.worker.run(&f.bot_id).await.unwrap();
            let failed = f.bot().await;
            assert!(failed.work.is_none());
            assert_eq!(failed.resources, BotResources::default());
            let remote = f.provider.0.lock().unwrap();
            assert!(
                remote.keys.is_empty() && remote.channel.is_none() && remote.route.is_none(),
                "{step} {after}"
            );
        }
    }
}

#[tokio::test]
async fn cleanup_sends_discovered_then_missing_retained_route_keys() {
    for (current, replacement, expected) in [
        (
            "z-retained",
            "a-replacement",
            &["route-a", "route-b", "z-retained", "a-replacement"][..],
        ),
        ("route-b", "route-b", &["route-a", "route-b"][..]),
        (
            "retained",
            "retained",
            &["route-a", "route-b", "retained"][..],
        ),
    ] {
        let f = Fixture::new().await;
        f.worker.run(&f.bot_id).await.unwrap();
        f.request_operation(BotOperation::Delete).await;
        let mut bot = f.bot().await;
        let revision = bot.revision;
        bot.revision += 1;
        bot.resources.credentials.route_key_id = Some(current.into());
        bot.resources.replacement = Some(BotCredentialSet {
            route_key_id: Some(replacement.into()),
            ..BotCredentialSet::default()
        });
        f.store.replace(revision, &bot).await.unwrap();
        {
            let mut remote = f.provider.0.lock().unwrap();
            remote.keys = [
                ("agent", BotKeyRole::Agent),
                ("route-a", BotKeyRole::Route),
                ("route-b", BotKeyRole::Route),
            ]
            .map(|(id, role)| (id.to_owned(), (role, String::new())))
            .into();
            remote.route.as_mut().unwrap().1 = "route-a".into();
            remote.calls.clear();
        }

        f.worker.run(&f.bot_id).await.unwrap();

        assert_eq!(f.bot().await.state, BotState::Deleted);
        let remote = f.provider.0.lock().unwrap();
        assert_eq!(remote.deleted_route_keys, expected);
        assert_eq!(
            remote.calls,
            [
                "channel",
                "delete_channel",
                "keys",
                "delete_routes",
                "revoke",
                "revoke",
                "revoke",
                "channel",
                "keys"
            ]
        );
    }
}

#[tokio::test]
async fn cleanup_failure_keeps_work_and_replays_without_minting() {
    for step in [
        "channel",
        "delete_channel",
        "keys",
        "delete_routes",
        "revoke",
    ] {
        let f = Fixture::new().await;
        f.worker.run(&f.bot_id).await.unwrap();
        f.request_operation(BotOperation::Delete).await;
        f.fail(step, false);
        assert!(f.worker.run(&f.bot_id).await.is_err());
        assert_eq!(f.bot().await.work.unwrap().operation, BotOperation::Delete);
        f.ready().await;
        f.worker.run(&f.bot_id).await.unwrap();
        assert_eq!(f.bot().await.state, BotState::Deleted);
        assert_eq!(
            f.provider
                .0
                .lock()
                .unwrap()
                .calls
                .iter()
                .filter(|s| s.as_str() == "mint_agent")
                .count(),
            1
        );
    }
}

#[tokio::test]
async fn rotation_prefers_a_matching_replacement_and_refuses_a_foreign_channel() {
    for foreign in [false, true] {
        let f = Fixture::new().await;
        f.worker.run(&f.bot_id).await.unwrap();
        f.request_operation(BotOperation::Rotate).await;
        let mut admitted = f.bot().await;
        let retained = admitted.resources.credentials.clone();
        let revision = admitted.revision;
        admitted.revision += 1;
        admitted.resources.replacement = Some(retained.clone());
        f.store.replace(revision, &admitted).await.unwrap();
        {
            let mut remote = f.provider.0.lock().unwrap();
            if foreign {
                remote.channel.as_mut().unwrap().route_key_id = "foreign".into();
            }
            remote.calls.clear();
        }

        let result = f.worker.run(&f.bot_id).await;
        let saved = f.bot().await;
        assert_eq!(saved.state, BotState::Active);
        assert_eq!(saved.generation, admitted.generation);
        assert_eq!(saved.resources.credentials, retained);
        let remote = f.provider.0.lock().unwrap();
        if foreign {
            assert_eq!(result, Err(BotError::Unavailable));
            assert_eq!(saved.work.unwrap().step, "dependency_retry");
            assert_eq!(saved.resources.replacement, Some(retained));
            assert_eq!(remote.calls, ["channel"]);
        } else {
            assert_eq!(result, Ok(()));
            assert!(saved.work.is_none());
            assert!(saved.resources.replacement.is_none());
            assert_eq!(
                remote.calls,
                ["channel", "configure_enabled", "set_route_key", "keys"]
            );
        }
    }
}

#[tokio::test]
async fn rotation_recovers_lost_replies_without_revoking_retained_keys() {
    for (step, after) in [
        ("mint_agent", true),
        ("mint_route", true),
        ("set_callback", true),
        ("configure_enabled", true),
        ("set_route_key", true),
        ("revoke", true),
    ] {
        let f = Fixture::new().await;
        f.worker.run(&f.bot_id).await.unwrap();
        f.request_operation(BotOperation::Rotate).await;
        f.fail(step, after);
        assert_eq!(f.worker.run(&f.bot_id).await, Err(BotError::Unavailable));
        f.ready().await;
        f.worker.run(&f.bot_id).await.unwrap();
        let bot = f.bot().await;
        assert_eq!(bot.state, BotState::Active);
        assert!(bot.work.is_none() && bot.resources.replacement.is_none());
        let remote = f.provider.0.lock().unwrap();
        assert_eq!(remote.keys.len(), 2);
        assert!(channel_uses_credentials(
            remote.channel.as_ref().unwrap(),
            &bot.resources.credentials,
        ));
    }
}

#[tokio::test]
async fn rotation_reconciles_a_provider_change_that_preceded_a_failed_channel_write() {
    let f = Fixture::new().await;
    f.worker.run(&f.bot_id).await.unwrap();
    f.request_operation(BotOperation::Rotate).await;
    f.provider.0.lock().unwrap().partial_binding = true;
    assert_eq!(f.worker.run(&f.bot_id).await, Err(BotError::Unavailable));
    {
        let remote = f.provider.0.lock().unwrap();
        assert_ne!(
            remote.provider_hash.as_ref().unwrap(),
            &remote.channel.as_ref().unwrap().agent_key_hash
        );
    }
    f.ready().await;
    f.worker.run(&f.bot_id).await.unwrap();
    let bot = f.bot().await;
    let remote = f.provider.0.lock().unwrap();
    assert_eq!(remote.keys.len(), 2);
    assert_eq!(
        remote.provider_hash,
        bot.resources.credentials.agent_key_hash
    );
}

use super::{
    depends_on, names, prerequisites, probe, ConfigError, CMAEG_NATIVE_DISCORD_ENABLED, STAGING,
    STAGING_SECRETS,
};
use std::collections::BTreeMap;

/// Retired Discord switches that older deployments can still supply.
pub(super) const RETIRED_DISCORD_SWITCHES: &[&str] = &[
    "CMAEG_DISCORD_CARD_EDITS_ENABLED",
    "CMAEG_DISCORD_CARD_EFFECTS_ENABLED",
    "CMAEG_DISCORD_FORMS_ENABLED",
    "CMAEG_DISCORD_INTERACTIONS_ENABLED",
    "CMAEG_DISCORD_MESSAGE_EVENTS_ENABLED",
    "CMAEG_DISCORD_MULTISELECT_ENABLED",
    "CMAEG_DISCORD_REACTIONS_ENABLED",
    "CMAEG_NATIVE_DISCORD_CONVERSATION_HISTORY_ENABLED",
    "CMAEG_NATIVE_DISCORD_EDITS_ENABLED",
    "CMAEG_NATIVE_DISCORD_MEDIA_CARD_EDITS_ENABLED",
    "CMAEG_NATIVE_DISCORD_MEDIA_CARD_REPLACEMENTS_ENABLED",
    "CMAEG_NATIVE_DISCORD_MEDIA_CARD_SETS_ENABLED",
    "CMAEG_NATIVE_DISCORD_MEDIA_CONTROLS_ENABLED",
    "CMAEG_NATIVE_DISCORD_MEDIA_EDITS_ENABLED",
    "CMAEG_NATIVE_DISCORD_MEDIA_EFFECTS_ENABLED",
    "CMAEG_NATIVE_DISCORD_MESSAGE_EFFECTS_ENABLED",
    "CMAEG_NATIVE_DISCORD_RECEIVED_REACTIONS_ENABLED",
    "CMAEG_NATIVE_DISCORD_THREAD_HISTORY_ENABLED",
    "CMAEG_NATIVE_DISCORD_THREAD_LIFECYCLE_ENABLED",
    "CMAEG_NATIVE_DISCORD_THREAD_METADATA_ENABLED",
    "CMAEG_NATIVE_DISCORD_WRITES_ENABLED",
];

#[test]
fn retired_lark_rollout_settings_are_ignored_at_startup() {
    let retired = [
        "CMAEG_LARK_FORMS_ENABLED",
        "CMAEG_LARK_MESSAGE_EFFECTS_WRITES_ENABLED",
        "CMAEG_LARK_RESOURCE_WRITES_ENABLED",
        "CMAEG_NATIVE_LARK_CONTROLS_ENABLED",
        "CMAEG_NATIVE_LARK_CONVERSATION_HISTORY_ENABLED",
        "CMAEG_NATIVE_LARK_FORMS_ENABLED",
        "CMAEG_NATIVE_LARK_INTAKE_ENABLED",
        "CMAEG_NATIVE_LARK_MEDIA_CARD_REPLACEMENTS_ENABLED",
        "CMAEG_NATIVE_LARK_MEDIA_CONTROLS_ENABLED",
        "CMAEG_NATIVE_LARK_MEDIA_ENABLED",
        "CMAEG_NATIVE_LARK_MESSAGE_EFFECTS_ENABLED",
        "CMAEG_NATIVE_LARK_MIXED_HISTORY_ENABLED",
        "CMAEG_NATIVE_LARK_MULTI_IMAGE_CONTROLS_ENABLED",
        "CMAEG_NATIVE_LARK_RECEIVED_REACTIONS_ENABLED",
        "CMAEG_NATIVE_LARK_STICKER_REPLIES_ENABLED",
        "CMAEG_NATIVE_LARK_STICKERS_ENABLED",
    ];
    for key in retired {
        assert!(prerequisites(key).is_none(), "{key}");
    }
    for value in ["false", "invalid"] {
        let overrides: Vec<_> = retired.iter().map(|&key| (key, value)).collect();
        probe(
            "retired Lark settings",
            STAGING,
            STAGING_SECRETS,
            &overrides,
            "on",
        );
    }
}

#[test]
fn retired_contract_write_keys_are_ignored() {
    use crate::effective_config::registry::flags;
    #[cfg(unix)]
    use std::os::unix::ffi::OsStrExt;

    const RETIRED_CONTRACT_WRITES: &[&str] = &[
        "CMAEG_RELAY_RAW_VERIFICATION_WRITES_ENABLED",
        "CMAEG_THREAD_CONTRACT_WRITES_ENABLED",
    ];
    for &key in RETIRED_CONTRACT_WRITES {
        assert!(flags::get(key).is_none());
        assert!(prerequisites(key).is_none());
        for name in names() {
            assert!(super::flag(name, &mut |queried| {
                assert_ne!(queried, key, "{name} queried a retired prerequisite");
                Err(std::env::VarError::NotPresent)
            })
            .unwrap());
        }
        for value in ["true", "false", "", "TRUE", "1", "invalid"] {
            probe(key, STAGING, STAGING_SECRETS, &[(key, value)], "on");
        }
    }
    probe("unset", STAGING, STAGING_SECRETS, &[], "on");
    for value in ["false", "invalid"] {
        let overrides: Vec<_> = RETIRED_CONTRACT_WRITES
            .iter()
            .map(|&key| (key, value))
            .collect();
        probe(value, STAGING, STAGING_SECRETS, &overrides, "on");
    }
    #[cfg(unix)]
    super::probe_with_env(
        "non-Unicode",
        STAGING,
        STAGING_SECRETS,
        RETIRED_CONTRACT_WRITES
            .iter()
            .map(|&key| (key, std::ffi::OsStr::from_bytes(&[0xff]))),
        "on",
    );
}

/// Every graduated gate as the started service reads it.
fn observed() -> Result<BTreeMap<&'static str, bool>, String> {
    use crate::config as c;
    let error = |error: ConfigError| error.to_string();
    // `crate::run` reads these before the configuration, and fails on any.
    c::CommonmarkRelay::from_env().map_err(error)?;
    c::nyxid_complete_replies_from_env().map_err(error)?;
    c::nyxid_native_media_from_env().map_err(error)?;
    c::relay_text_edits_from_env().map_err(error)?;
    c::lark_cards_from_env().map_err(error)?;
    c::consumer_interactions_from_env().map_err(error)?;
    c::whatsapp_interactions_from_env().map_err(error)?;
    c::whatsapp_templates_from_env().map_err(error)?;
    c::telegram_message_effects_from_env().map_err(error)?;
    let mut observed = BTreeMap::from([(
        "CMAEG_TELEGRAM_MEDIA_EFFECTS_ENABLED",
        c::telegram_media_effects_from_env().map_err(error)?,
    )]);
    let config = c::Config::from_env().map_err(error)?;
    // `serve` and storage composition read these before any network call.
    let replicas = crate::replicas::config::Config::from_env()?;
    config
        .console
        .validate_replica_mode(replicas.enabled)
        .map_err(error)?;
    crate::channels::mutation::enabled_from_env().map_err(error)?;
    c::owner_keys::Settings::from_env().map_err(|error| error.to_string())?;
    let discord = &config.native_discord;
    observed.extend([
        (CMAEG_NATIVE_DISCORD_ENABLED, discord.enabled),
        (
            "CMAEG_NATIVE_DISCORD_DISCOVERY_ENABLED",
            discord.discovery_enabled,
        ),
        (
            "CMAEG_NATIVE_DISCORD_RICH_CONTENT_ENABLED",
            discord.rich_content_enabled,
        ),
        (
            "CMAEG_NATIVE_DISCORD_FORWARDS_ENABLED",
            discord.forwards_enabled,
        ),
        (
            "CMAEG_NATIVE_TELEGRAM_TOPIC_LIFECYCLE_ENABLED",
            config.native_telegram_topic_lifecycle_enabled,
        ),
        (
            "CMAEG_NATIVE_TELEGRAM_TOPIC_CREATION_ENABLED",
            config.native_telegram_topic_creation_enabled,
        ),
        (
            "CMAEG_NATIVE_TELEGRAM_GENERAL_TOPIC_LIFECYCLE_ENABLED",
            config.native_telegram_general_topic_lifecycle_enabled,
        ),
        (
            "CMAEG_NATIVE_TELEGRAM_MESSAGE_EVENTS_WRITES_ENABLED",
            config.native_telegram_message_events_writes_enabled,
        ),
        (
            "CMAEG_NATIVE_TELEGRAM_MEDIA_CONTROL_EDITS_ENABLED",
            config.native_telegram_media_control_edits_enabled,
        ),
        (
            "CMAEG_NATIVE_TELEGRAM_MEDIA_CONTROLS_ENABLED",
            config.native_telegram_media_controls_enabled,
        ),
        (
            "CMAEG_NATIVE_SPLIT_TEXT_REFS_ENABLED",
            config.native_split_text_refs_enabled,
        ),
        (
            "CMAEG_NATIVE_TELEGRAM_MEDIA_EDITS_ENABLED",
            config.native_telegram_media_edits_enabled,
        ),
        (
            "CMAEG_NATIVE_WHATSAPP_FORMS_ENABLED",
            config.native_whatsapp_forms_enabled,
        ),
        ("CMAEG_NATIVE_TYPING_ENABLED", config.native_typing_enabled),
        (
            "CMAEG_NATIVE_MEDIA_PRESENTATIONS_ENABLED",
            config.native_media_presentations_enabled,
        ),
        (
            "CMAEG_NATIVE_TELEGRAM_STRUCTURED_REPLIES_ENABLED",
            config.native_telegram_structured_replies_enabled,
        ),
        (
            "CMAEG_NATIVE_WHATSAPP_STRUCTURED_REPLIES_ENABLED",
            config.native_whatsapp_structured_replies_enabled,
        ),
        (
            "CMAEG_NATIVE_TELEGRAM_ALBUMS_ENABLED",
            config.native_telegram_albums_enabled,
        ),
        (
            "CMAEG_NATIVE_WHATSAPP_INTERACTIONS_ENABLED",
            config.native_whatsapp_interactions_enabled,
        ),
        (
            "CMAEG_NATIVE_WHATSAPP_REACTIONS_ENABLED",
            config.native_whatsapp_reactions_enabled,
        ),
        (
            "CMAEG_NATIVE_TELEGRAM_RECEIVED_REACTIONS_ENABLED",
            config.native_telegram_received_reactions_enabled,
        ),
        (
            "CMAEG_NATIVE_WHATSAPP_MEDIA_ENABLED",
            config.native_whatsapp_media_enabled,
        ),
        (
            "CMAEG_OUTBOUND_MESSAGES_WRITES_ENABLED",
            config.outbound_messages_writes_enabled,
        ),
    ]);
    Ok(observed)
}

/// Check that the loaded gates match: every gate except those switched off
/// (and their unset dependents) is on.
pub(super) fn check(off: &[&str]) {
    let observed = observed().unwrap_or_else(|error| panic!("off={off:?}: {error}"));
    let observed_names: Vec<_> = observed.keys().copied().collect();
    let mut graduated: Vec<_> = names().collect();
    graduated.sort_unstable();
    assert_eq!(
        observed_names, graduated,
        "every graduated gate is observed"
    );
    for (name, enabled) in observed {
        let expected = !off.iter().any(|gate| depends_on(name, gate));
        assert_eq!(enabled, expected, "{name} with {off:?} switched off");
    }
}

const RETIRED_ROUTING_SWITCHES: &[&str] = &[
    "CMAEG_ROUTED_RECOVERY_ENABLED",
    "CMAEG_ROUTED_ADMISSION_ENABLED",
    "CMAEG_CUSTOM_DURABLE_EXECUTION_ENABLED",
    "CMAEG_NATIVE_QUOTED_CONTEXT_ENABLED",
];

#[test]
fn retired_routing_keys_are_never_looked_up_by_graduated_flags() {
    use crate::effective_config::registry::flags;
    use std::env::VarError;

    for key in RETIRED_ROUTING_SWITCHES {
        assert!(flags::get(key).is_none(), "{key} still has a descriptor");
        assert!(prerequisites(key).is_none(), "{key} is still graduated");
    }
    for name in names() {
        assert!(super::flag(name, &mut |key| {
            assert!(!RETIRED_ROUTING_SWITCHES.contains(&key), "read {key}");
            Err(VarError::NotPresent)
        })
        .unwrap());
    }
}

#[test]
fn retired_routing_switches_are_ignored_during_startup_configuration() {
    let origins = [
        ("CMAEG_PUBLIC_URL", "https://gateway.example"),
        ("CMAEG_CMA_BASE_URL", "https://manager.example"),
        ("CMAEG_NYXID_BASE_URL", "https://identity.example"),
    ];
    probe(
        "retired routing inputs",
        &origins,
        &["CMAEG_MASTER_KEYS", "CMAEG_CMA_SERVICE_TOKEN"],
        &[],
        "retired-routing",
    );
}

pub(super) fn check_retired_routing_inputs() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;

    let check = |discord_enabled| {
        let config = crate::config::Config::from_env().unwrap();
        assert!(config.routing.execution_records.contains("selected-record"));
        assert!(!config.routing.execution_records.contains("other-record"));
        let discord = config.native_discord;
        assert_eq!(discord.enabled, discord_enabled);
        assert_eq!(discord.discovery_enabled, discord_enabled);
        assert_eq!(discord.rich_content_enabled, discord_enabled);
        assert_eq!(discord.forwards_enabled, discord_enabled);
        config.routing
    };
    std::env::set_var("CMAEG_ROUTED_CHANNEL_RECORDS", "selected-record");
    let baseline = check(true);
    for value in ["true", "false", "", "TRUE", "1", "invalid"]
        .map(OsStr::new)
        .into_iter()
        .chain([OsStr::from_bytes(&[0xff])])
    {
        for key in RETIRED_ROUTING_SWITCHES {
            std::env::set_var(key, value);
            assert_eq!(check(true), baseline, "{key}={value:?}");
            std::env::remove_var(key);
        }
        for key in RETIRED_ROUTING_SWITCHES {
            std::env::set_var(key, value);
        }
        assert_eq!(check(true), baseline, "all retired keys set to {value:?}");
        std::env::set_var(CMAEG_NATIVE_DISCORD_ENABLED, "false");
        assert_eq!(check(false), baseline);
        std::env::remove_var(CMAEG_NATIVE_DISCORD_ENABLED);
        for key in RETIRED_ROUTING_SWITCHES {
            std::env::remove_var(key);
        }
    }
}

const RETIRED_WHATSAPP_SWITCHES: &[&str] = &[
    "CMAEG_NATIVE_WHATSAPP_FLOW_WRITES_ENABLED",
    "CMAEG_NATIVE_WHATSAPP_GROUPS_ENABLED",
    "CMAEG_NATIVE_WHATSAPP_GROUPS_WRITES_ENABLED",
    "CMAEG_NATIVE_WHATSAPP_MEDIA_CONTROLS_ENABLED",
    "CMAEG_NATIVE_WHATSAPP_MESSAGE_EVENTS_ENABLED",
    "CMAEG_NATIVE_WHATSAPP_OUTBOUND_MEDIA_ENABLED",
    "CMAEG_NATIVE_WHATSAPP_TEMPLATES_ENABLED",
    "CMAEG_NATIVE_WHATSAPP_WRITES_ENABLED",
];

#[test]
fn retired_whatsapp_keys_are_absent_from_graduated_lookups() {
    use crate::effective_config::registry::flags;
    use std::env::VarError;

    for name in RETIRED_WHATSAPP_SWITCHES {
        assert!(flags::get(name).is_none(), "{name} still has a descriptor");
        assert!(prerequisites(name).is_none(), "{name} is still graduated");
    }
    for name in names() {
        assert!(super::flag(name, &mut |key| {
            assert!(!RETIRED_WHATSAPP_SWITCHES.contains(&key), "read {key}");
            Err(VarError::NotPresent)
        })
        .unwrap());
    }
}

#[test]
fn retired_whatsapp_inputs_are_ignored_during_startup() {
    let origins = [
        ("CMAEG_PUBLIC_URL", "https://gateway.example"),
        ("CMAEG_CMA_BASE_URL", "https://manager.example"),
        ("CMAEG_NYXID_BASE_URL", "https://identity.example"),
    ];
    probe(
        "retired WhatsApp inputs",
        &origins,
        &["CMAEG_MASTER_KEYS", "CMAEG_CMA_SERVICE_TOKEN"],
        &[],
        "retired-whatsapp",
    );
}

pub(super) fn check_retired_whatsapp_inputs() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt as _};

    let check_config = || {
        let config = crate::Config::from_env().unwrap();
        assert!(config.native_whatsapp_forms_enabled);
        assert!(config.native_whatsapp_interactions_enabled);
        assert!(config.native_whatsapp_media_enabled);
        assert!(config.native_whatsapp_reactions_enabled);
        assert!(config.native_whatsapp_structured_replies_enabled);
        assert!(!crate::config::whatsapp_templates_from_env().unwrap());
    };
    check_config();
    for value in ["true", "false", "", "TRUE", "1", "invalid"]
        .map(OsStr::new)
        .into_iter()
        .chain([OsStr::from_bytes(&[0xff])])
    {
        for key in RETIRED_WHATSAPP_SWITCHES {
            std::env::set_var(key, value);
            check_config();
            std::env::remove_var(key);
        }
        for key in RETIRED_WHATSAPP_SWITCHES {
            std::env::set_var(key, value);
        }
        check_config();
        for key in RETIRED_WHATSAPP_SWITCHES {
            std::env::remove_var(key);
        }
    }
    std::env::set_var("CMAEG_WHATSAPP_TEMPLATES_ENABLED", "true");
    assert!(crate::config::whatsapp_templates_from_env().unwrap());
    std::env::set_var("CMAEG_WHATSAPP_TEMPLATES_ENABLED", "invalid");
    assert!(crate::config::whatsapp_templates_from_env().is_err());
}

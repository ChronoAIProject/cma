use super::{
    depends_on, names, prerequisites, probe, ConfigError, CMAEG_NATIVE_DISCORD_ENABLED,
    CMAEG_ROUTED_RECOVERY_ENABLED, STAGING, STAGING_SECRETS,
};
use std::collections::BTreeMap;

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
    let mut observed = BTreeMap::from([
        (
            "CMAEG_NATIVE_DISCORD_EDITS_ENABLED",
            c::native_discord_edits_from_env().map_err(error)?,
        ),
        (
            "CMAEG_NATIVE_DISCORD_MESSAGE_EFFECTS_ENABLED",
            c::native_discord_effects_from_env().map_err(error)?,
        ),
        (
            "CMAEG_NATIVE_DISCORD_MEDIA_EFFECTS_ENABLED",
            c::native_discord_media_effects_from_env().map_err(error)?,
        ),
        (
            "CMAEG_NATIVE_DISCORD_THREAD_METADATA_ENABLED",
            c::native_discord_thread_metadata_from_env().map_err(error)?,
        ),
        (
            "CMAEG_DISCORD_INTERACTIONS_ENABLED",
            c::discord_interactions_from_env().map_err(error)?,
        ),
        (
            "CMAEG_DISCORD_FORMS_ENABLED",
            c::discord_forms_from_env().map_err(error)?,
        ),
        (
            "CMAEG_DISCORD_CARD_EFFECTS_ENABLED",
            c::discord_card_effects_from_env().map_err(error)?,
        ),
        (
            "CMAEG_DISCORD_CARD_EDITS_ENABLED",
            c::discord_card_edits_from_env().map_err(error)?,
        ),
        (
            "CMAEG_DISCORD_MULTISELECT_ENABLED",
            c::discord_multiselect_from_env().map_err(error)?,
        ),
        (
            "CMAEG_DISCORD_MESSAGE_EVENTS_ENABLED",
            c::discord_message_events_from_env().map_err(error)?,
        ),
        (
            "CMAEG_TELEGRAM_MEDIA_EFFECTS_ENABLED",
            c::telegram_media_effects_from_env().map_err(error)?,
        ),
    ]);
    let config = c::Config::from_env().map_err(error)?;
    // `serve` and storage composition read these before any network call.
    let replicas = crate::replicas::config::Config::from_env()?;
    config
        .console
        .validate_replica_mode(replicas.enabled)
        .map_err(error)?;
    crate::channels::mutation::enabled_from_env().map_err(error)?;
    c::owner_keys::Settings::from_env().map_err(|error| error.to_string())?;
    let routing = &config.routing;
    let discord = &config.native_discord;
    observed.extend([
        (
            "CMAEG_CUSTOM_DURABLE_EXECUTION_ENABLED",
            routing.custom_durable_execution_enabled,
        ),
        (
            "CMAEG_NATIVE_QUOTED_CONTEXT_ENABLED",
            routing.quoted_context_enabled,
        ),
        ("CMAEG_ROUTED_ADMISSION_ENABLED", routing.admission_enabled),
        (CMAEG_ROUTED_RECOVERY_ENABLED, routing.recovery_enabled),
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
        ("CMAEG_GITHUB_ENABLED", config.github_enabled),
        (
            "CMAEG_NATIVE_BOT_MENTIONS_WRITES_ENABLED",
            config.native_bot_mentions_writes_enabled,
        ),
        (
            "CMAEG_THREAD_CONTRACT_WRITES_ENABLED",
            config.thread_contract_writes_enabled,
        ),
        (
            "CMAEG_MULTI_CONSUMER_WRITES_ENABLED",
            config.multi_consumer_writes_enabled,
        ),
        (
            "CMAEG_DYNAMIC_SOURCES_WRITES_ENABLED",
            config.dynamic_sources_writes_enabled,
        ),
        (
            "CMAEG_DISCORD_REACTIONS_ENABLED",
            config.native_discord_reactions_enabled,
        ),
        (
            "CMAEG_NATIVE_DISCORD_CONVERSATION_HISTORY_ENABLED",
            config.native_discord_conversation_history_enabled,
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
            "CMAEG_NATIVE_DISCORD_THREAD_LIFECYCLE_ENABLED",
            config.native_discord_thread_lifecycle_enabled,
        ),
        (
            "CMAEG_NATIVE_DISCORD_THREAD_HISTORY_ENABLED",
            config.native_discord_thread_history_enabled,
        ),
        (
            "CMAEG_NATIVE_TELEGRAM_MESSAGE_EVENTS_WRITES_ENABLED",
            config.native_telegram_message_events_writes_enabled,
        ),
        (
            "CMAEG_NATIVE_LARK_WRITES_ENABLED",
            config.native_lark_writes_enabled,
        ),
        (
            "CMAEG_NATIVE_WHATSAPP_GROUPS_WRITES_ENABLED",
            config.native_whatsapp_groups_writes_enabled,
        ),
        (
            "CMAEG_NATIVE_WHATSAPP_GROUPS_ENABLED",
            config.native_whatsapp_groups_enabled,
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
            "CMAEG_NATIVE_DISCORD_MEDIA_CONTROLS_ENABLED",
            config.native_discord_media_controls_enabled,
        ),
        (
            "CMAEG_NATIVE_DISCORD_MEDIA_CARD_EDITS_ENABLED",
            config.native_discord_media_card_edits_enabled,
        ),
        (
            "CMAEG_NATIVE_DISCORD_MEDIA_CARD_SETS_ENABLED",
            config.native_discord_media_card_sets_enabled,
        ),
        (
            "CMAEG_NATIVE_DISCORD_MEDIA_CARD_REPLACEMENTS_ENABLED",
            config.native_discord_media_card_replacements_enabled,
        ),
        (
            "CMAEG_NATIVE_DISCORD_MEDIA_EDITS_ENABLED",
            config.native_discord_media_edits_enabled,
        ),
        (
            "CMAEG_NATIVE_WHATSAPP_MESSAGE_EVENTS_ENABLED",
            config.native_whatsapp_message_events_enabled,
        ),
        (
            "CMAEG_NATIVE_WHATSAPP_FORMS_ENABLED",
            config.native_whatsapp_forms_enabled,
        ),
        (
            "CMAEG_NATIVE_WHATSAPP_FLOW_WRITES_ENABLED",
            config.native_whatsapp_flow_writes_enabled,
        ),
        ("CMAEG_NATIVE_TYPING_ENABLED", config.native_typing_enabled),
        (
            "CMAEG_NATIVE_WHATSAPP_WRITES_ENABLED",
            config.native_whatsapp_writes_enabled,
        ),
        (
            "CMAEG_NATIVE_LARK_THREAD_START_ENABLED",
            config.native_lark_thread_start_enabled,
        ),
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
            "CMAEG_NATIVE_LARK_OUTBOUND_MEDIA_ENABLED",
            config.native_lark_outbound_media_enabled,
        ),
        (
            "CMAEG_NATIVE_WHATSAPP_OUTBOUND_MEDIA_ENABLED",
            config.native_whatsapp_outbound_media_enabled,
        ),
        (
            "CMAEG_NATIVE_WHATSAPP_INTERACTIONS_ENABLED",
            config.native_whatsapp_interactions_enabled,
        ),
        (
            "CMAEG_NATIVE_WHATSAPP_MEDIA_CONTROLS_ENABLED",
            config.native_whatsapp_media_controls_enabled,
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
            "CMAEG_NATIVE_DISCORD_RECEIVED_REACTIONS_ENABLED",
            config.native_discord_received_reactions_enabled,
        ),
        (
            "CMAEG_NATIVE_WHATSAPP_TEMPLATES_ENABLED",
            config.native_whatsapp_templates_enabled,
        ),
        (
            "CMAEG_NATIVE_WHATSAPP_MEDIA_ENABLED",
            config.native_whatsapp_media_enabled,
        ),
        (
            "CMAEG_NATIVE_DISCORD_WRITES_ENABLED",
            config.native_discord_writes_enabled,
        ),
        (
            "CMAEG_RELAY_RAW_VERIFICATION_WRITES_ENABLED",
            config.relay_raw_verification_writes_enabled,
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

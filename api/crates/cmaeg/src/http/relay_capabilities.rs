//! Authenticated authoring discovery, independent from native connection setup.
use crate::channels::management::ManagementState;
pub use cmaeg_http::http::relay_capabilities::{
    RelayAuthoringCapabilities, RelayPlatformCapability, RelayVerificationCapability,
};

pub(super) fn view(state: &ManagementState) -> RelayAuthoringCapabilities {
    let platforms = cmaeg_http::http::relay_capabilities::platforms();
    RelayAuthoringCapabilities {
        custom_durable_execution_enabled: Some(state.custom_durable_execution_enabled),
        routed_custom_sync_enabled: Some(state.routed_custom_sync_enabled),
        response_recovery_providers: Some(state.providers.response_recovery_providers()),
        native_lark_writes_enabled: Some(state.native_lark_admission_enabled),
        native_lark_controls_enabled: Some(state.native_lark_admission_enabled),
        native_lark_forms_enabled: Some(state.native_lark_admission_enabled),
        native_lark_intake_enabled: Some(state.native_lark_admission_enabled),
        native_telegram_message_events_enabled: Some(
            state.native_telegram_message_events_writes_enabled
                && state.native_telegram_durable_admission_enabled,
        ),
        native_telegram_member_joins_enabled: Some(state.telegram_member_join_authoring()),
        relay_telegram_member_joins_enabled: Some(state.relay_telegram_member_join_authoring()),
        native_telegram_topic_lifecycle_enabled: Some(
            state.native_telegram_topic_lifecycle_enabled
                && state.native_telegram_durable_admission_enabled,
        ),
        native_telegram_topic_creation_enabled: Some(
            state.native_telegram_topic_creation_enabled
                && state.native_telegram_durable_admission_enabled,
        ),
        native_telegram_general_topic_lifecycle_enabled: Some(
            state.native_telegram_general_topic_lifecycle_enabled
                && state.native_telegram_topic_lifecycle_enabled
                && state.native_telegram_durable_admission_enabled,
        ),
        native_discord_thread_history_enabled: Some(state.native_discord_thread_history_enabled),
        native_lark_conversation_history_enabled: Some(true),
        native_discord_conversation_history_enabled: Some(
            state.native_discord_conversation_history_enabled,
        ),
        native_discord_thread_lifecycle_enabled: Some(
            state.native_discord_thread_lifecycle_enabled,
        ),
        native_discord_reactions_enabled: Some(state.native_discord_reactions_enabled),
        native_discord_rich_content_enabled: Some(state.native_discord.discovery_enabled()),
        native_discord_forwards_enabled: Some(state.native_discord.discovery_enabled()),
        native_discord_writes_enabled: Some(state.native_discord_writes_enabled),
        native_discord_auto_activation_enabled: Some(
            state.native_discord.discovery_enabled() && state.native_discord_admission_enabled,
        ),
        native_discord_capacity: Some(crate::discord::selection::MAX_RECORDS),
        native_whatsapp_writes_enabled: Some(state.native_whatsapp_admission_enabled),
        native_whatsapp_message_events_enabled: Some(state.native_whatsapp_admission_enabled),
        native_whatsapp_forms_enabled: Some(state.whatsapp_forms_available()),
        native_whatsapp_flow_writes_enabled: Some(
            state.whatsapp_flows_ready && state.native_whatsapp_admission_enabled,
        ),
        native_whatsapp_groups_writes_enabled: Some(state.native_whatsapp_admission_enabled),
        native_whatsapp_auto_activation_enabled: Some(state.native_whatsapp_admission_enabled),
        dynamic_sources_writes_enabled: true,
        outbound_messages_writes_enabled: Some(state.outbound_admission().is_ok()),
        native_media_writes_enabled: Some(
            state
                .outbound_relay
                .as_ref()
                .is_some_and(|relay| relay.native_media_enabled()),
        ),
        relay_raw_verification_writes_enabled: true,
        lark_resource_writes_enabled: Some(true),
        lark_message_effects_writes_enabled: Some(true),
        multi_consumer_writes_enabled: true,
        native_bot_mentions_writes_enabled: true,
        thread_contract_writes_enabled: true,
        platforms,
    }
}

//! The single gate every management write of a channel definition passes.
//!
//! Readers of a new stored shape ship in an image before any writer of it
//! (phase R before phase W): an image that cannot parse a stored definition
//! refuses its channel, so storing a shape before every replica and every
//! rollback target reads it would break channels during a rollout. Until an
//! extension's flag is on, a write may therefore store only what an older
//! image reads, except for two writes that never introduce anything new:
//! carrying an existing extension through unchanged, and removing extensions.
//!
//! The gate runs before any other definition check and before the provider
//! sees the write, so a refused write reports exactly the error it got
//! before readers widened and never touches the provider.
use cmaeg_core::{
    channel::{ChannelDefinition, Source},
    ValidationError,
};

#[path = "write_gate_extensions.rs"]
mod extensions;
use extensions::SourceExtension;

/// Refusal of new or changed raw-event verification sources.
pub const RELAY_RAW_VERIFICATION_DISABLED: &str = "relay_raw_verification_writes_disabled";

/// Flags that admit writes of new stored shapes. Default off until explicitly enabled.
#[derive(Debug, Clone, Copy, Default)]
pub struct WriteFlags {
    pub durable_custom_execution: bool,
    pub native_lark: bool,
    /// Admits verified native thread contracts after every reader supports them.
    pub thread_contract: bool,
    /// Admits Discord/WhatsApp raw verification without enabling dynamic topology.
    pub relay_raw_verification: bool,
    /// Exact proxy bindings are admitted only after compatible readers deploy.
    pub lark_resources: bool,
    pub lark_message_effects: bool,
    /// Admits new existing-group opt-ins after compatible group readers deploy.
    pub native_whatsapp_groups: bool,
    pub native_whatsapp: bool,
    pub native_whatsapp_forms: bool,
    pub native_whatsapp_message_events: bool,
    /// Admits native Discord sources and credential revisions after reader rollout.
    pub native_discord: bool,
    pub telegram_message_events: bool,
    pub telegram_member_joins: bool,
    pub relay_telegram_member_joins: bool,
    pub discord_thread_history: bool,
    pub telegram_topic_lifecycle: bool,
    pub telegram_topic_creation: bool,
    pub discord_thread_lifecycle: bool,
    pub native_lark_conversation_history: bool,
    pub discord_conversation_history: bool,
    pub discord_reactions: bool,
}

/// Enforce the remaining write gates before provider operations.
pub(crate) fn check(
    current: Option<&ChannelDefinition>,
    next: &ChannelDefinition,
    flags: WriteFlags,
) -> Result<(), ValidationError> {
    super::custom_execution::write_gate(current, next, flags.durable_custom_execution)?;
    super::native_telegram::check_write(current, next, flags)?;
    super::relay_telegram::check_write(current, next, flags.relay_telegram_member_joins)?;
    if let Some(index) = next.sources.iter().position(|source| {
        matches!(
            source,
            Source::NyxidRelay {
                lark_message_effects: Some(_),
                ..
            }
        ) && !flags.lark_message_effects
            && !current.is_some_and(|old| old.sources.contains(source))
    }) {
        return Err(ValidationError::new(
            format!("/sources/{index}/lark_message_effects"),
            "lark_message_effects_writes_disabled",
        ));
    }
    if let Some(index) = next.sources.iter().position(|source| {
        matches!(
            source,
            Source::NyxidRelay {
                lark_resources: Some(_),
                ..
            }
        ) && !flags.lark_resources
            && !current.is_some_and(|old| old.sources.contains(source))
    }) {
        return Err(ValidationError::new(
            format!("/sources/{index}/lark_resources"),
            "lark_resource_writes_disabled",
        ));
    }
    if let Some(index) = next.sources.iter().position(|source| {
        matches!(
            source,
            Source::Discord {
                thread_history: true,
                ..
            }
        ) && !flags.discord_thread_history
            && !current.is_some_and(|old| old.sources.contains(source))
    }) {
        return Err(ValidationError::new(
            format!("/sources/{index}/thread_history"),
            "discord_thread_history_disabled",
        ));
    }
    if let Some(index) = next.sources.iter().position(|source| {
        matches!(
            source,
            Source::Discord {
                thread_lifecycle: true,
                ..
            }
        ) && !flags.discord_thread_lifecycle
            && !current.is_some_and(|old| old.sources.contains(source))
    }) {
        return Err(ValidationError::new(
            format!("/sources/{index}/thread_lifecycle"),
            "discord_thread_lifecycle_disabled",
        ));
    }
    if let Some(index) = next.sources.iter().position(|source| {
        matches!(
            source,
            Source::Discord {
                conversation_history: true,
                ..
            }
        ) && !flags.discord_conversation_history
            && !current.is_some_and(|old| old.sources.contains(source))
    }) {
        return Err(ValidationError::new(
            format!("/sources/{index}/conversation_history"),
            "discord_conversation_history_disabled",
        ));
    }
    if let Some(index) = next.sources.iter().position(|source| {
        matches!(source, Source::Discord { intents, .. } if intents & crate::discord::REACTION_INTENTS != 0)
            && !flags.discord_reactions
            && !current.is_some_and(|old| old.sources.contains(source))
    }) {
        return Err(ValidationError::new(
            format!("/sources/{index}/intents"), "discord_reactions_disabled",
        ));
    }
    if let Some(index) = next.sources.iter().position(|source| {
        matches!(source, Source::NativeLark(s) if s.conversation_history)
            && !flags.native_lark_conversation_history
            && !current.is_some_and(|old| old.sources.contains(source))
    }) {
        return Err(ValidationError::new(
            format!("/sources/{index}/conversation_history"),
            "native_lark_conversation_history_disabled",
        ));
    }
    if next.reply.thread_contract.is_some()
        && !flags.thread_contract
        && !current.is_some_and(|old| old.reply.thread_contract == next.reply.thread_contract)
    {
        return Err(ValidationError::new(
            "/reply/thread_contract",
            "thread_contract_writes_disabled",
        ));
    }
    if let Some(index) = next.sources.iter().position(|source| {
        matches!(
            source,
            Source::NyxidRelay {
                verify_raw_event: true,
                ..
            }
        )
    }) {
        if !flags.relay_raw_verification
            && !current.is_some_and(|old| SourceExtension::of(old) == SourceExtension::of(next))
        {
            return Err(ValidationError::new(
                format!("/sources/{index}/verify_raw_event"),
                RELAY_RAW_VERIFICATION_DISABLED,
            ));
        }
    }
    let native_lark = |d: &ChannelDefinition| {
        (
            d.sources
                .iter()
                .filter(|s| matches!(s, Source::NativeLark(_)))
                .cloned()
                .collect::<Vec<_>>(),
            d.secrets.native_lark.clone(),
        )
    };
    let value = native_lark(next);
    if (!value.0.is_empty() || value.1.is_some())
        && !flags.native_lark
        && !current.is_some_and(|old| {
            let mut reduced = old.clone();
            for source in &mut reduced.sources {
                if let Source::NativeLark(s) = source {
                    if next.sources.iter().any(|n| matches!(n, Source::NativeLark(n) if !n.conversation_history && n.identity == s.identity)) {
                        s.conversation_history = false;
                    }
                }
            }
            native_lark(&reduced) == value
        })
    {
        return Err(ValidationError::new(
            "/sources/native_lark",
            "native_lark_writes_disabled",
        ));
    }
    if !flags.native_whatsapp_message_events {
        for source in &next.sources {
            if let Source::Whatsapp {
                message_events: true,
                app_id,
                waba_id,
                phone_number_id,
                ..
            } = source
            {
                if !current.is_some_and(|old| old.sources.iter().any(|previous| matches!(previous,
                    Source::Whatsapp { message_events: true, app_id: a, waba_id: w, phone_number_id: p, .. }
                    if a == app_id && w == waba_id && p == phone_number_id))) {
                    return Err(ValidationError::new("/sources/whatsapp/message_events", "native_whatsapp_message_events_disabled"));
                }
            }
        }
    }
    if !flags.native_whatsapp_forms {
        for source in &next.sources {
            if let Source::Whatsapp {
                forms_enabled: true,
                app_id,
                waba_id,
                phone_number_id,
                ..
            } = source
            {
                let retained = current.is_some_and(|old| old.sources.iter().any(|source| {
                    matches!(source, Source::Whatsapp { forms_enabled: true, app_id: a, waba_id: w, phone_number_id: p, .. }
                        if a == app_id && w == waba_id && p == phone_number_id)
                }));
                if !retained {
                    return Err(ValidationError::new(
                        "/sources/whatsapp/forms_enabled",
                        "native_whatsapp_forms_writes_disabled",
                    ));
                }
            }
        }
    }
    if !flags.native_whatsapp_groups {
        for source in &next.sources {
            if let Source::Whatsapp {
                app_id,
                waba_id,
                phone_number_id,
                group_ids,
                ..
            } = source
            {
                let retained = |id: &String| {
                    current.is_some_and(|old| {
                        old.sources.iter().any(|source| {
                            matches!(source, Source::Whatsapp {
                                app_id: a, waba_id: w, phone_number_id: p,
                                group_ids: old_ids, ..
                            } if a == app_id && w == waba_id
                                && p == phone_number_id && old_ids.contains(id))
                        })
                    })
                };
                if group_ids.iter().any(|id| !retained(id)) {
                    return Err(ValidationError::new(
                        "/sources/whatsapp/group_ids",
                        "native_whatsapp_groups_writes_disabled",
                    ));
                }
            }
        }
    }
    let whatsapp = |d: &ChannelDefinition| {
        (
            d.sources
                .iter()
                .filter(|s| matches!(s, Source::Whatsapp { .. }))
                .cloned()
                .collect::<Vec<_>>(),
            d.secrets.whatsapp.clone(),
        )
    };
    let next_whatsapp = whatsapp(next);
    if (!next_whatsapp.0.is_empty() || next_whatsapp.1.is_some())
        && !flags.native_whatsapp
        && !current.is_some_and(|old| {
            old.secrets.whatsapp == next.secrets.whatsapp
                && next_whatsapp.0.iter().all(|source| {
                    old.sources.iter().any(|previous| {
                        crate::whatsapp::groups::retained_or_reduced(previous, source)
                    })
                })
        })
    {
        return Err(ValidationError::new(
            "/sources",
            "native_whatsapp_writes_disabled",
        ));
    }
    let discord = |d: &ChannelDefinition| {
        (
            d.sources
                .iter()
                .filter(|s| matches!(s, Source::Discord { .. }))
                .cloned()
                .collect::<Vec<_>>(),
            d.secrets.discord_bot_token.clone(),
        )
    };
    let next_discord = discord(next);
    if (!next_discord.0.is_empty() || next_discord.1.is_some())
        && !flags.native_discord
        && !current.is_some_and(|old| discord(old) == next_discord)
    {
        return Err(ValidationError::new(
            "/sources",
            "native_discord_writes_disabled",
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "write_gate_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "raw_verification_tests.rs"]
mod raw_verification_tests;

use cma_effective_config::{ReadPhase::Startup, Scope::Serve, Setting};

macro_rules! flags {
    (@phase $phase:ident) => { $phase };
    (@phase) => { Startup };
    ($($name:ident $(: $phase:ident)? $(=> $dependencies:expr)?;)*) => {
        cma_effective_config::settings! {
            FLAGS {
                $(pub(crate) $name: bool = Setting::boolean(stringify!($name), Serve, flags!(@phase $($phase)?))
                    $(.with_dependencies($dependencies))?;)*
            }
        }

        pub(crate) fn get(name: &str) -> Option<&'static Setting<bool>> {
            match name {
                $(stringify!($name) => Some(&$name),)*
                _ => None,
            }
        }
    };
}

flags! {
    CMAEG_ACCEPTED_ANSWER_RECEIPTS_ENABLED;
    CMAEG_BINDING_PREPARATION_ENABLED;
    CMAEG_CHANNEL_CANCEL_CREATE_ENABLED;
    CMAEG_CHANNEL_CREATE_FENCE_REQUIRED;
    CMAEG_CHANNEL_MUTATION_CUSTODY_ENABLED;
    CMAEG_CHANNEL_PROFILE_REVISIONS_ENABLED;
    CMAEG_CHANNEL_UPDATE_RECEIPTS_ENABLED;
    CMAEG_EXTERNAL_OUTCOME_OBSERVATION_ENABLED;
    CMAEG_LEGACY_ROUTED_RECOVERY_PACING_ENABLED;
    CMAEG_EVENT_SIDE_MESSAGES_ENABLED;
    CMAEG_MANAGED_TELEGRAM_SETUP_ENABLED;
    CMAEG_MEDIA_CONTINUATIONS_ENABLED;
    CMAEG_NATIVE_DISCORD_AUTHORITY_REFUSED_BACKOFF_ENABLED;
    CMAEG_NATIVE_DISCORD_VOICE_ENABLED;
    CMAEG_NATIVE_TELEGRAM_MEMBER_JOINS_ENABLED;
    CMAEG_NATIVE_WHATSAPP_FORMS_ENABLED;
    CMAEG_NATIVE_WHATSAPP_INTERACTIONS_ENABLED;
    CMAEG_NATIVE_WHATSAPP_MEDIA_ENABLED;
    CMAEG_NATIVE_WHATSAPP_REACTIONS_ENABLED;
    CMAEG_NATIVE_WHATSAPP_STRUCTURED_REPLIES_ENABLED;
    CMAEG_NYXID_COMMONMARK_LARK_FEISHU_DISCORD_ENABLED;
    CMAEG_NYXID_COMMONMARK_RELAY_ENABLED;
    CMAEG_OUTBOUND_MESSAGES_WRITES_ENABLED;
    CMAEG_PROVIDER_EXECUTION_ATTRIBUTION_ENABLED;
    CMAEG_PROVIDER_START_MEASUREMENT_ENABLED;
    CMAEG_RELAY_TELEGRAM_MEMBER_JOINS_ENABLED;
    CMAEG_ROUTED_PREPARATION_ACKNOWLEDGEMENT_ENABLED;
}

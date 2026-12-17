use std::{sync::OnceLock, time::Duration};

use cma_effective_config::{
    Descriptor, Labels, Protected,
    ReadPhase::{Conditional, Startup},
    Registry,
    Scope::Serve,
    Service, Setting,
};

#[path = "flags.rs"]
pub(crate) mod flags;

mod runtime;
pub(crate) use runtime::*;

cma_effective_config::settings! {
    CORE {
        pub(crate) CMAEG_RUNTIME_SWITCH_SOURCE: Labels = Setting::labels("CMAEG_RUNTIME_SWITCH_SOURCE", Serve, Startup, &["environment", "platform"]);
        pub(crate) RUST_LOG: Protected = Setting::protected("RUST_LOG", Serve, Startup);
        pub(crate) CMAEG_NYXID_TURN_TRACE_ENABLED: bool = Setting::boolean("CMAEG_NYXID_TURN_TRACE_ENABLED", Serve, Startup);
        pub(crate) CMAEG_LISTEN: Protected = Setting::protected("CMAEG_LISTEN", Serve, Startup);
        pub(crate) CMAEG_METRICS_LISTEN: Protected = Setting::protected("CMAEG_METRICS_LISTEN", Serve, Startup);
        pub(crate) CMAEG_PROVIDERS: Protected = Setting::protected("CMAEG_PROVIDERS", Serve, Startup);
        pub(crate) CMAEG_PROVIDER_MAX_INFLIGHT: u64 = Setting::unsigned("CMAEG_PROVIDER_MAX_INFLIGHT", Serve, Startup);
        pub(crate) CMAEG_MONGODB_URI: Protected = Setting::protected("CMAEG_MONGODB_URI", Serve, Conditional);
        pub(crate) CMAEG_MONGODB_DATABASE: Protected = Setting::protected("CMAEG_MONGODB_DATABASE", Serve, Conditional);
        pub(crate) CMAEG_NYXID_CLIENT_ID: Protected = Setting::protected("CMAEG_NYXID_CLIENT_ID", Serve, Conditional);
        pub(crate) CMAEG_NYXID_CLIENT_SECRET: Protected = Setting::protected("CMAEG_NYXID_CLIENT_SECRET", Serve, Conditional);
        pub(crate) CMAEG_REPLICAS_ENABLED: bool = Setting::boolean("CMAEG_REPLICAS_ENABLED", Serve, Startup);
        pub(crate) KUBERNETES_SERVICE_HOST: Protected = Setting::protected("KUBERNETES_SERVICE_HOST", Serve, Startup);
        pub(crate) CMAEG_REPLICA_ADDRESS: Protected = Setting::protected("CMAEG_REPLICA_ADDRESS", Serve, Conditional).with_dependencies(&["CMAEG_LISTEN"]);
        pub(crate) CMAEG_REQUEST_AUDIT_ENABLED: bool = Setting::boolean("CMAEG_REQUEST_AUDIT_ENABLED", Serve, Startup);
        pub(crate) CMAEG_CONTEXT_DIAGNOSTICS_ENABLED: bool = Setting::boolean("CMAEG_CONTEXT_DIAGNOSTICS_ENABLED", Serve, Startup);
        pub(crate) HTTP_PORT: u64 = Setting::unsigned("http_listener_port", Serve, Startup).as_effect().with_dependencies(&["CMAEG_LISTEN"]);
        pub(crate) METRICS_PORT: u64 = Setting::unsigned("metrics_listener_port", Serve, Startup).as_effect().with_dependencies(&["CMAEG_METRICS_LISTEN"]);
        pub(crate) DISCORD_MEDIA_EDITS: bool = Setting::boolean("discord_media_card_edits", Serve, Startup).as_effect();
        pub(crate) DISCORD_MEDIA_REPLACEMENTS: bool = Setting::boolean("discord_media_card_replacements", Serve, Startup).as_effect();
    }
}

cma_effective_config::settings! {
    DURATIONS {
        pub(crate) CMAEG_PROVIDER_CONNECT_TIMEOUT_MS: Duration = Setting::duration("CMAEG_PROVIDER_CONNECT_TIMEOUT_MS", Serve, Startup);
        pub(crate) CMAEG_PROVIDER_REQUEST_TIMEOUT_MS: Duration = Setting::duration("CMAEG_PROVIDER_REQUEST_TIMEOUT_MS", Serve, Startup);
        pub(crate) CMAEG_CHANNEL_CACHE_TTL_MS: Duration = Setting::duration("CMAEG_CHANNEL_CACHE_TTL_MS", Serve, Startup);
        pub(crate) CMAEG_CHANNEL_NEGATIVE_TTL_MS: Duration = Setting::duration("CMAEG_CHANNEL_NEGATIVE_TTL_MS", Serve, Startup);
        pub(crate) CMAEG_RESTORE_TIMEOUT_MS: Duration = Setting::duration("CMAEG_RESTORE_TIMEOUT_MS", Serve, Startup);
        pub(crate) CMAEG_JWKS_TTL_MS: Duration = Setting::duration("CMAEG_JWKS_TTL_MS", Serve, Startup);
        pub(crate) CMAEG_TURN_TIMEOUT_MS: Duration = Setting::duration("CMAEG_TURN_TIMEOUT_MS", Serve, Startup);
        pub(crate) CMAEG_BUSY_RETRY_MAX_MS: Duration = Setting::duration("CMAEG_BUSY_RETRY_MAX_MS", Serve, Startup);
        pub(crate) CMAEG_NYXID_REPLY_TIMEOUT_MS: Duration = Setting::duration("CMAEG_NYXID_REPLY_TIMEOUT_MS", Serve, Startup);
        pub(crate) CMAEG_HEARTBEAT_MS: Duration = Setting::duration("CMAEG_HEARTBEAT_MS", Serve, Startup);
        pub(crate) CMAEG_DRAIN_SECONDS: Duration = Setting::duration("CMAEG_DRAIN_SECONDS", Serve, Startup);
    }
}

cma_effective_config::settings! {
    SERVICE_SETTINGS {
        pub(crate) CMAEG_ACK_TEXT: Protected = Setting::protected("CMAEG_ACK_TEXT", Serve, Startup);
        pub(crate) CMAEG_ADVERTISE_PUBLIC_API_URL: bool = Setting::boolean("CMAEG_ADVERTISE_PUBLIC_API_URL", Serve, Startup);
        pub(crate) CMAEG_BINDING_REPLACEMENT_BINDINGS: Protected = Setting::protected("CMAEG_BINDING_REPLACEMENT_BINDINGS", Serve, Startup);
        pub(crate) CMAEG_CHANNEL_CACHE_MAX: u64 = Setting::unsigned("CMAEG_CHANNEL_CACHE_MAX", Serve, Startup);
        pub(crate) CMAEG_CMA_BASE_URL: Protected = Setting::protected("CMAEG_CMA_BASE_URL", Serve, Startup);
        pub(crate) CMAEG_CMA_CLIENT_ID: Protected = Setting::protected("CMAEG_CMA_CLIENT_ID", Serve, Startup);
        pub(crate) CMAEG_CMA_CLIENT_SECRET: Protected = Setting::protected("CMAEG_CMA_CLIENT_SECRET", Serve, Startup);
        pub(crate) CMAEG_CMA_RECORD_ORIGIN_ALIASES: Protected = Setting::protected("CMAEG_CMA_RECORD_ORIGIN_ALIASES", Serve, Startup);
        pub(crate) CMAEG_CMA_SERVICE_TOKEN: Protected = Setting::protected("CMAEG_CMA_SERVICE_TOKEN", Serve, Startup);
        pub(crate) CMAEG_CMA_SERVICE_TOKEN_FILE: Protected = Setting::protected("CMAEG_CMA_SERVICE_TOKEN_FILE", Serve, Startup);
        pub(crate) CMAEG_CONSOLE_PUBLIC_URL: Protected = Setting::protected("CMAEG_CONSOLE_PUBLIC_URL", Serve, Startup);
        pub(crate) CMAEG_CONSUMER_INTERACTIONS_ENABLED: bool = Setting::boolean("CMAEG_CONSUMER_INTERACTIONS_ENABLED", Serve, Startup);
        pub(crate) CMAEG_FAILURE_TEXT: Protected = Setting::protected("CMAEG_FAILURE_TEXT", Serve, Startup);
        pub(crate) CMAEG_INGRESS_INFLIGHT: u64 = Setting::unsigned("CMAEG_INGRESS_INFLIGHT", Serve, Startup);
        pub(crate) CMAEG_INGRESS_MAX_BODY: u64 = Setting::unsigned("CMAEG_INGRESS_MAX_BODY", Serve, Startup);
        pub(crate) CMAEG_LARK_CARDS_ENABLED: bool = Setting::boolean("CMAEG_LARK_CARDS_ENABLED", Serve, Startup);
        pub(crate) CMAEG_MASTER_KEYS: Protected = Setting::protected("CMAEG_MASTER_KEYS", Serve, Startup);
        pub(crate) CMAEG_MASTER_KEYS_FILE: Protected = Setting::protected("CMAEG_MASTER_KEYS_FILE", Serve, Startup);
        pub(crate) CMAEG_MEDIA_ENABLED: bool = Setting::boolean("CMAEG_MEDIA_ENABLED", Serve, Startup);
        pub(crate) CMAEG_MEDIA_TOOL_PROVIDERS: Protected = Setting::protected("CMAEG_MEDIA_TOOL_PROVIDERS", Serve, Startup);
        pub(crate) CMAEG_NATIVE_DISCORD_CHANNEL_RECORDS: Protected = Setting::protected("CMAEG_NATIVE_DISCORD_CHANNEL_RECORDS", Serve, Startup);
        pub(crate) CMAEG_NON_HUMAN_PROVIDERS: Protected = Setting::protected("CMAEG_NON_HUMAN_PROVIDERS", Serve, Startup);
        pub(crate) CMAEG_NYXID_BASE_URL: Protected = Setting::protected("CMAEG_NYXID_BASE_URL", Serve, Startup);
        pub(crate) CMAEG_NYXID_COMPLETE_REPLIES: bool = Setting::boolean("CMAEG_NYXID_COMPLETE_REPLIES", Serve, Startup);
        pub(crate) CMAEG_NYXID_NATIVE_MEDIA_ENABLED: bool = Setting::boolean("CMAEG_NYXID_NATIVE_MEDIA_ENABLED", Serve, Startup);
        pub(crate) CMAEG_PUBLIC_API_ALIASES: Protected = Setting::protected("CMAEG_PUBLIC_API_ALIASES", Serve, Startup);
        pub(crate) CMAEG_PUBLIC_API_URL: Protected = Setting::protected("CMAEG_PUBLIC_API_URL", Serve, Startup);
        pub(crate) CMAEG_PUBLIC_URL: Protected = Setting::protected("CMAEG_PUBLIC_URL", Serve, Startup);
        pub(crate) CMAEG_RELAY_TEXT_EDITS_ENABLED: bool = Setting::boolean("CMAEG_RELAY_TEXT_EDITS_ENABLED", Serve, Startup);
        pub(crate) CMAEG_RESTORE_RATE_PER_MINUTE: u64 = Setting::unsigned("CMAEG_RESTORE_RATE_PER_MINUTE", Serve, Startup);
        pub(crate) CMAEG_ROUTED_CHANNEL_RECORDS: Protected = Setting::protected("CMAEG_ROUTED_CHANNEL_RECORDS", Serve, Startup);
        pub(crate) CMAEG_TELEGRAM_MESSAGE_EFFECTS_ENABLED: bool = Setting::boolean("CMAEG_TELEGRAM_MESSAGE_EFFECTS_ENABLED", Serve, Startup);
        pub(crate) CMAEG_TOOLS_NYXID_SLUG: Protected = Setting::protected("CMAEG_TOOLS_NYXID_SLUG", Serve, Startup);
        pub(crate) CMAEG_WHATSAPP_INTERACTIONS_ENABLED: bool = Setting::boolean("CMAEG_WHATSAPP_INTERACTIONS_ENABLED", Serve, Startup);
        pub(crate) CMAEG_WHATSAPP_TEMPLATES_ENABLED: bool = Setting::boolean("CMAEG_WHATSAPP_TEMPLATES_ENABLED", Serve, Startup);
    }
}

pub(super) fn registry() -> Registry {
    Registry::new(Service::EventGateway, descriptors())
}

pub(crate) fn setting_name(word: &str) -> Option<&'static str> {
    descriptors()
        .iter()
        .map(|setting| setting.name())
        .find(|name| *name == word)
}

fn descriptors() -> &'static [&'static Descriptor] {
    static DESCRIPTORS: OnceLock<Vec<&'static Descriptor>> = OnceLock::new();
    DESCRIPTORS.get_or_init(|| {
        [
            CORE,
            flags::FLAGS,
            DURATIONS,
            SERVICE_SETTINGS,
            MEDIA,
            CONSOLE,
            MISC,
            EFFECTS,
        ]
        .concat()
    })
}

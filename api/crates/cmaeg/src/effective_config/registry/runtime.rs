use super::*;
use cma_effective_config::Labels;

cma_effective_config::settings! {
    MEDIA {
        pub(crate) CMAEG_MEDIA_MAX_BYTES: u64 = Setting::unsigned("CMAEG_MEDIA_MAX_BYTES", Serve, Startup);
        pub(crate) CMAEG_MEDIA_INFLIGHT_BYTES: u64 = Setting::unsigned("CMAEG_MEDIA_INFLIGHT_BYTES", Serve, Startup);
        pub(crate) CMAEG_MEDIA_RESPONSE_BYTES: u64 = Setting::unsigned("CMAEG_MEDIA_RESPONSE_BYTES", Serve, Startup);
        pub(crate) CMAEG_MEDIA_MAX_JOBS: u64 = Setting::unsigned("CMAEG_MEDIA_MAX_JOBS", Serve, Startup);
        pub(crate) CMAEG_MEDIA_CACHE_BYTES: u64 = Setting::unsigned("CMAEG_MEDIA_CACHE_BYTES", Serve, Startup);
        pub(crate) CMAEG_MEDIA_RATE_PER_MINUTE: u64 = Setting::unsigned("CMAEG_MEDIA_RATE_PER_MINUTE", Serve, Startup);
        pub(crate) CMAEG_MEDIA_DOWNLOAD_BYTES_PER_HOUR: u64 = Setting::unsigned("CMAEG_MEDIA_DOWNLOAD_BYTES_PER_HOUR", Serve, Startup);
        pub(crate) CMAEG_MEDIA_LINK_TTL_SECONDS: u64 = Setting::unsigned("CMAEG_MEDIA_LINK_TTL_SECONDS", Serve, Startup);
        pub(crate) CMAEG_MEDIA_PREPARE_BUDGET_MS: Duration = Setting::duration("CMAEG_MEDIA_PREPARE_BUDGET_MS", Serve, Startup);
        pub(crate) CMAEG_STT_MAX_SECONDS: u64 = Setting::unsigned("CMAEG_STT_MAX_SECONDS", Serve, Startup);
        pub(crate) CMAEG_STT_MAX_BYTES: u64 = Setting::unsigned("CMAEG_STT_MAX_BYTES", Serve, Startup);
        pub(crate) CMAEG_STT_RATE_PER_MINUTE: u64 = Setting::unsigned("CMAEG_STT_RATE_PER_MINUTE", Serve, Startup);
        pub(crate) CMAEG_STT_CHANNEL_SECONDS_PER_HOUR: u64 = Setting::unsigned("CMAEG_STT_CHANNEL_SECONDS_PER_HOUR", Serve, Startup);
        pub(crate) CMAEG_STT_SECONDS_PER_HOUR: u64 = Setting::unsigned("CMAEG_STT_SECONDS_PER_HOUR", Serve, Startup);
        pub(crate) CMAEG_STT_EAGER_MAX_SECONDS: u64 = Setting::unsigned("CMAEG_STT_EAGER_MAX_SECONDS", Serve, Startup);
        pub(crate) CMAEG_STT_URL: Protected = Setting::protected("CMAEG_STT_URL", Serve, Startup);
        pub(crate) CMAEG_STT_MODEL: Protected = Setting::protected("CMAEG_STT_MODEL", Serve, Startup);
        pub(crate) CMAEG_STT_FORMATS: Protected = Setting::protected("CMAEG_STT_FORMATS", Serve, Startup);
        pub(crate) CMAEG_STT_TIMEOUT_MS: Duration = Setting::duration("CMAEG_STT_TIMEOUT_MS", Serve, Startup);
        pub(crate) CMAEG_STT_API_KEY: Protected = Setting::protected("CMAEG_STT_API_KEY", Serve, Conditional).with_dependencies(&["CMAEG_STT_URL"]);
        pub(crate) CMAEG_MEDIA_VIDEO_FRAMES: u64 = Setting::unsigned("CMAEG_MEDIA_VIDEO_FRAMES", Serve, Startup);
        pub(crate) CMAEG_MEDIA_FFMPEG_DIR: Protected = Setting::protected("CMAEG_MEDIA_FFMPEG_DIR", Serve, Startup);
    }
}

cma_effective_config::settings! {
    CONSOLE {
        pub(crate) CMAEG_CONSOLE_ENABLED: bool = Setting::boolean("CMAEG_CONSOLE_ENABLED", Serve, Startup);
        pub(crate) CMAEG_CONSOLE_SHARED_SESSIONS: bool = Setting::boolean("CMAEG_CONSOLE_SHARED_SESSIONS", Serve, Startup);
        pub(crate) CMAEG_CONSOLE_NYXID_PUBLIC_URL: Protected = Setting::protected("CMAEG_CONSOLE_NYXID_PUBLIC_URL", Serve, Startup);
        pub(crate) CMAEG_CONSOLE_CLIENT_ID: Protected = Setting::protected("CMAEG_CONSOLE_CLIENT_ID", Serve, Startup);
        pub(crate) CMAEG_CONSOLE_CLIENT_SECRET: Protected = Setting::protected("CMAEG_CONSOLE_CLIENT_SECRET", Serve, Startup);
        pub(crate) CMAEG_CONSOLE_LOGIN_RATE_PER_MINUTE: u64 = Setting::unsigned("CMAEG_CONSOLE_LOGIN_RATE_PER_MINUTE", Serve, Startup);
        pub(crate) CMAEG_CONSOLE_SESSION_TTL_MS: Duration = Setting::duration("CMAEG_CONSOLE_SESSION_TTL_MS", Serve, Startup);
        pub(crate) CMAEG_CONSOLE_SESSION_IDLE_MS: Duration = Setting::duration("CMAEG_CONSOLE_SESSION_IDLE_MS", Serve, Startup);
        pub(crate) CMAEG_CONSOLE_SESSIONS_MAX: u64 = Setting::unsigned("CMAEG_CONSOLE_SESSIONS_MAX", Serve, Startup);
        pub(crate) CMAEG_CONSOLE_SESSIONS_PER_SUBJECT: u64 = Setting::unsigned("CMAEG_CONSOLE_SESSIONS_PER_SUBJECT", Serve, Startup);
        pub(crate) CMAEG_CONSOLE_INDEX_MAX_RECORDS: u64 = Setting::unsigned("CMAEG_CONSOLE_INDEX_MAX_RECORDS", Serve, Startup);
        pub(crate) CMAEG_CONSOLE_INDEX_RESYNC_MS: Duration = Setting::duration("CMAEG_CONSOLE_INDEX_RESYNC_MS", Serve, Startup);
        pub(crate) CMAEG_CONSOLE_SUMMARY_CACHE_MAX: u64 = Setting::unsigned("CMAEG_CONSOLE_SUMMARY_CACHE_MAX", Serve, Startup);
        pub(crate) CMAEG_CONSOLE_CHANNEL_IDS_MAX: u64 = Setting::unsigned("CMAEG_CONSOLE_CHANNEL_IDS_MAX", Serve, Startup);
        pub(crate) CMAEG_CONSOLE_ACTIVITY_PER_CHANNEL: u64 = Setting::unsigned("CMAEG_CONSOLE_ACTIVITY_PER_CHANNEL", Serve, Startup);
        pub(crate) CMAEG_CONSOLE_ACTIVITY_MAX_BYTES: u64 = Setting::unsigned("CMAEG_CONSOLE_ACTIVITY_MAX_BYTES", Serve, Startup);
        pub(crate) CMAEG_CONSOLE_PRODUCERS_PER_CHANNEL: u64 = Setting::unsigned("CMAEG_CONSOLE_PRODUCERS_PER_CHANNEL", Serve, Startup);
    }
}

cma_effective_config::settings! {
    MISC {
        pub(crate) CMAEG_ACTIVITY_HISTORY_ENABLED: bool = Setting::boolean("CMAEG_ACTIVITY_HISTORY_ENABLED", Serve, Startup);
        pub(crate) CMAEG_ACTIVITY_HISTORY_CAPTURE: bool = Setting::boolean("CMAEG_ACTIVITY_HISTORY_CAPTURE", Serve, Startup);
        pub(crate) CMAEG_ACTIVITY_HISTORY_RETENTION_DAYS: u64 = Setting::unsigned("CMAEG_ACTIVITY_HISTORY_RETENTION_DAYS", Serve, Startup);
        pub(crate) CMAEG_WORKER_CREDENTIAL_TRACKING_ENABLED: bool = Setting::boolean("CMAEG_WORKER_CREDENTIAL_TRACKING_ENABLED", Serve, Startup);
        pub(crate) CMAEG_OWNER_KEYS_ENABLED: bool = Setting::boolean("CMAEG_OWNER_KEYS_ENABLED", Serve, Startup);
        pub(crate) CMAEG_OWNER_KEY_SERVICE_ID: Protected = Setting::protected("CMAEG_OWNER_KEY_SERVICE_ID", Serve, Startup);
        pub(crate) CMAEG_OWNER_KEY_CUTOVER_ID: Protected = Setting::protected("CMAEG_OWNER_KEY_CUTOVER_ID", Serve, Startup);
        pub(crate) MONGO_STORAGE: bool = Setting::boolean("mongo_storage", Serve, Startup).as_effect().with_dependencies(&["CMAEG_MONGODB_AUTHORITY_MODE"]);
        pub(crate) TRANSFORMER: bool = Setting::boolean("transformer", Serve, Startup).as_effect().with_dependencies(&["CMAEG_MEDIA_ENABLED", "CMAEG_MEDIA_FFMPEG_DIR"]);
        pub(crate) STT_ENABLED: bool = Setting::boolean("stt_enabled", Serve, Startup).as_effect().with_dependencies(&["CMAEG_STT_URL"]);
        pub(crate) OWNER_KEY_AUTH: bool = Setting::boolean("owner_key_auth", Serve, Startup).as_effect().with_dependencies(&["CMAEG_OWNER_KEYS_ENABLED", "CMAEG_OWNER_KEY_CUTOVER_ID"]);
        pub(crate) CMAEG_MONGODB_AUTHORITY_MODE: Labels = Setting::labels("CMAEG_MONGODB_AUTHORITY_MODE", Serve, Conditional, &["isolated", "shared-schema"]);
    }
}

cma_effective_config::settings! {
    EFFECTS {
        pub(crate) WHATSAPP_FORMS: bool = Setting::boolean("whatsapp_forms", Serve, Startup).as_effect()
            .with_dependencies(&["CMAEG_NATIVE_WHATSAPP_FORMS_ENABLED", "CMAEG_ROUTED_ADMISSION_ENABLED", "CMAEG_ROUTED_RECOVERY_ENABLED"]);
        pub(crate) WHATSAPP_FLOW_WRITES: bool = Setting::boolean("whatsapp_flow_writes", Serve, Startup).as_effect()
            .with_dependencies(&["CMAEG_NATIVE_WHATSAPP_FLOW_WRITES_ENABLED", "CMAEG_ROUTED_ADMISSION_ENABLED", "CMAEG_ROUTED_RECOVERY_ENABLED"]);
        pub(crate) LARK_CONTROLS: bool = Setting::boolean("native_lark_controls", Serve, Startup).as_effect()
            .with_dependencies(&["CMAEG_NATIVE_LARK_CONTROLS_ENABLED", "CMAEG_NATIVE_LARK_INTAKE_ENABLED", "CMAEG_ROUTED_ADMISSION_ENABLED", "CMAEG_ROUTED_RECOVERY_ENABLED"]);
        pub(crate) LARK_THREAD_START: bool = Setting::boolean("native_lark_thread_start", Serve, Startup).as_effect()
            .with_dependencies(&["CMAEG_NATIVE_LARK_THREAD_START_ENABLED", "CMAEG_NATIVE_LARK_INTAKE_ENABLED", "CMAEG_ROUTED_ADMISSION_ENABLED", "CMAEG_ROUTED_RECOVERY_ENABLED"]);
        pub(crate) TELEGRAM_INGRESS_EFFECTS: bool = Setting::boolean("telegram_ingress_effects", Serve, Startup).as_effect()
            .with_dependencies(&["CMAEG_TELEGRAM_MESSAGE_EFFECTS_ENABLED", "CMAEG_NATIVE_TELEGRAM_RECEIVED_REACTIONS_ENABLED"]);
        pub(crate) LARK_MEDIA_CONTROLS: bool = Setting::boolean("lark_media_controls", Serve, Startup).as_effect()
            .with_dependencies(&["CMAEG_NATIVE_LARK_MEDIA_CONTROLS_ENABLED", "native_lark_controls"]);
        pub(crate) WHATSAPP_STRUCTURED_REPLIES: bool = Setting::boolean("whatsapp_structured_replies", Serve, Startup).as_effect()
            .with_dependencies(&["CMAEG_NATIVE_WHATSAPP_STRUCTURED_REPLIES_ENABLED", "CMAEG_NATIVE_WHATSAPP_WRITES_ENABLED"]);
        pub(crate) DISCORD_EFFECTS_ISSUANCE: bool = Setting::boolean("discord_effects_issuance", Serve, Startup).as_effect()
            .with_dependencies(&["CMAEG_NATIVE_DISCORD_MESSAGE_EFFECTS_ENABLED", "CMAEG_NATIVE_DISCORD_EDITS_ENABLED", "CMAEG_NATIVE_DISCORD_MEDIA_EFFECTS_ENABLED"]);
        pub(crate) CUSTOM_DURABLE_EXECUTION: bool = Setting::boolean("custom_durable_execution", Serve, Startup).as_effect()
            .with_dependencies(&["CMAEG_CUSTOM_DURABLE_EXECUTION_ENABLED", "CMAEG_ROUTED_RECOVERY_ENABLED", "CMAEG_ROUTED_ADMISSION_ENABLED", "CMAEG_MULTI_CONSUMER_WRITES_ENABLED"]);
        pub(crate) TELEGRAM_TOPIC_CREATION: bool = Setting::boolean("telegram_topic_creation", Serve, Startup).as_effect()
            .with_dependencies(&["CMAEG_NATIVE_TELEGRAM_TOPIC_CREATION_ENABLED", "CMAEG_ROUTED_RECOVERY_ENABLED", "CMAEG_ROUTED_ADMISSION_ENABLED"]);
        pub(crate) TELEGRAM_TOPIC_LIFECYCLE: bool = Setting::boolean("telegram_topic_lifecycle", Serve, Startup).as_effect()
            .with_dependencies(&["CMAEG_NATIVE_TELEGRAM_TOPIC_LIFECYCLE_ENABLED", "CMAEG_ROUTED_RECOVERY_ENABLED", "CMAEG_ROUTED_ADMISSION_ENABLED"]);
        pub(crate) TELEGRAM_GENERAL_TOPIC_LIFECYCLE: bool = Setting::boolean("telegram_general_topic_lifecycle", Serve, Startup).as_effect()
            .with_dependencies(&["CMAEG_NATIVE_TELEGRAM_GENERAL_TOPIC_LIFECYCLE_ENABLED", "telegram_topic_lifecycle"]);
        pub(crate) DISCORD_THREAD_LIFECYCLE: bool = Setting::boolean("discord_thread_lifecycle", Serve, Startup).as_effect()
            .with_dependencies(&["CMAEG_NATIVE_DISCORD_THREAD_LIFECYCLE_ENABLED"]);
    }
}

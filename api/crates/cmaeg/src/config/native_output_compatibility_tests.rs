use super::{probe, read};
use crate::{
    auth::CreatorAuthenticator, http::ManagementState, providers::ProviderClient,
    records::RecordClient, Config,
};
use std::{sync::Arc, time::Duration};

const OUTPUT_SWITCHES: &[&str] = &[
    "CMAEG_NATIVE_MEDIA_PRESENTATIONS_ENABLED",
    "CMAEG_NATIVE_SPLIT_TEXT_REFS_ENABLED",
    "CMAEG_NATIVE_TELEGRAM_ALBUMS_ENABLED",
    "CMAEG_NATIVE_TELEGRAM_RECEIVED_REACTIONS_ENABLED",
    "CMAEG_NATIVE_TELEGRAM_STRUCTURED_REPLIES_ENABLED",
    "CMAEG_NATIVE_TYPING_ENABLED",
    "CMAEG_NATIVE_WHATSAPP_FORMS_ENABLED",
    "CMAEG_NATIVE_WHATSAPP_INTERACTIONS_ENABLED",
    "CMAEG_NATIVE_WHATSAPP_MEDIA_ENABLED",
    "CMAEG_NATIVE_WHATSAPP_REACTIONS_ENABLED",
    "CMAEG_NATIVE_WHATSAPP_STRUCTURED_REPLIES_ENABLED",
];

#[test]
fn graduated_native_output_switches_preserve_default_and_explicit_off() {
    for &name in OUTPUT_SWITCHES {
        assert!(read(name, &[]).unwrap(), "{name} unset");
        assert!(!read(name, &[(name, "false")]).unwrap(), "{name}=false");
    }
}

#[test]
fn native_typing_respects_explicit_off_with_platform_writes_enabled() {
    let base = [
        ("CMAEG_PUBLIC_URL", "https://gateway.example"),
        ("CMAEG_CMA_BASE_URL", "https://manager.example"),
        ("CMAEG_NYXID_BASE_URL", "https://identity.example"),
    ];
    let secrets = ["CMAEG_MASTER_KEYS", "CMAEG_CMA_SERVICE_TOKEN"];
    probe("typing unset", &base, &secrets, &[], "native-typing-on");
    probe(
        "typing explicitly off",
        &base,
        &secrets,
        &[("CMAEG_NATIVE_TYPING_ENABLED", "false")],
        "native-typing-off",
    );
}

pub(super) fn check_typing(expected: bool) {
    let config = Config::from_env().unwrap();
    assert!(config.native_discord.enabled && config.routing.recovery_enabled);
    let mut state = ManagementState::new(
        Arc::new(
            ProviderClient::new(
                config.providers.clone(),
                Duration::from_secs(1),
                Duration::from_secs(1),
                1,
            )
            .unwrap(),
        ),
        Arc::new(RecordClient::new(&config.management.cma_base_url, "unused").unwrap()),
        Arc::new(CreatorAuthenticator::new(&config.management.nyxid_base_url).unwrap()),
        config.management.clone(),
        config.channel_cache.clone(),
    );
    state.native_whatsapp_admission_enabled = true;
    state.native_whatsapp_writes_enabled = true;
    state.native_discord_admission_enabled = true;
    state.native_discord_writes_enabled = true;
    assert_eq!(
        crate::serve::native_typing(&config, &state)
            .unwrap()
            .is_some(),
        expected
    );
}

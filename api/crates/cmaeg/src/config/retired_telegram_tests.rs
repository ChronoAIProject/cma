use super::{prerequisites, probe_with_env, STAGING, STAGING_SECRETS};
use std::ffi::OsStr;

const RETIRED_TELEGRAM_SWITCHES: &[&str] = &[
    "CMAEG_TELEGRAM_MEDIA_EFFECTS_ENABLED",
    "CMAEG_NATIVE_TELEGRAM_GENERAL_TOPIC_LIFECYCLE_ENABLED",
    "CMAEG_NATIVE_TELEGRAM_MEDIA_CONTROLS_ENABLED",
    "CMAEG_NATIVE_TELEGRAM_MEDIA_CONTROL_EDITS_ENABLED",
    "CMAEG_NATIVE_TELEGRAM_MEDIA_EDITS_ENABLED",
    "CMAEG_NATIVE_TELEGRAM_MESSAGE_EVENTS_WRITES_ENABLED",
    "CMAEG_NATIVE_TELEGRAM_TOPIC_CREATION_ENABLED",
    "CMAEG_NATIVE_TELEGRAM_TOPIC_LIFECYCLE_ENABLED",
];

#[test]
fn retired_telegram_switches_are_ignored_during_startup_configuration() {
    for &key in RETIRED_TELEGRAM_SWITCHES {
        assert!(prerequisites(key).is_none(), "{key}");
        assert!(
            crate::effective_config::registry::flags::get(key).is_none(),
            "{key}"
        );
    }

    let values = ["true", "false", "", "TRUE", "1", "invalid"].map(OsStr::new);
    let mut values = values.to_vec();
    #[cfg(unix)]
    values.push(std::os::unix::ffi::OsStrExt::from_bytes(b"\xff"));

    let attestation = (
        "CMAEG_TELEGRAM_MESSAGE_EFFECTS_ENABLED",
        OsStr::new("false"),
    );
    let run = |label: &str, overrides: &[(&str, &OsStr)]| {
        probe_with_env(
            label,
            STAGING,
            STAGING_SECRETS,
            overrides
                .iter()
                .copied()
                .chain(std::iter::once(attestation)),
            "telegram-attestation-off",
        );
    };
    run("retired Telegram switches unset", &[]);
    for value in values {
        let all: Vec<_> = RETIRED_TELEGRAM_SWITCHES
            .iter()
            .map(|&key| (key, value))
            .collect();
        run(
            &format!("all retired Telegram switches set to {value:?}"),
            &all,
        );
        for &(key, value) in &all {
            run(&format!("{key} set to {value:?}"), &[(key, value)]);
        }
    }
}

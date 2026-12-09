use super::{names, prerequisites, probe_with_env, STAGING, STAGING_SECRETS};
use std::ffi::OsStr;

const RETIRED_SHARED_NATIVE_SWITCHES: &[&str] = &[
    "CMAEG_NATIVE_MEDIA_PRESENTATIONS_ENABLED",
    "CMAEG_NATIVE_SPLIT_TEXT_REFS_ENABLED",
    "CMAEG_NATIVE_TYPING_ENABLED",
];

#[test]
fn retired_shared_native_switches_are_ignored_during_startup_configuration() {
    for &key in RETIRED_SHARED_NATIVE_SWITCHES {
        assert!(!names().any(|active| active == key), "{key}");
        assert!(prerequisites(key).is_none(), "{key}");
        assert!(
            crate::effective_config::registry::flags::get(key).is_none(),
            "{key}"
        );
    }

    let run = |label: &str, overrides: &[(&str, &OsStr)]| {
        probe_with_env(
            label,
            STAGING,
            STAGING_SECRETS,
            overrides.iter().copied(),
            "on",
        );
    };
    run("retired shared native switches unset", &[]);
    for value in ["true", "false", "invalid"] {
        let overrides: Vec<_> = RETIRED_SHARED_NATIVE_SWITCHES
            .iter()
            .map(|&key| (key, OsStr::new(value)))
            .collect();
        run(value, &overrides);
    }
}

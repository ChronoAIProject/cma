use super::{prerequisites, probe, probe_with_env, STAGING, STAGING_SECRETS};

const RETIRED_LARK_SWITCHES: &[&str] = &[
    "CMAEG_NATIVE_LARK_OUTBOUND_MEDIA_ENABLED",
    "CMAEG_NATIVE_LARK_THREAD_START_ENABLED",
    "CMAEG_NATIVE_LARK_WRITES_ENABLED",
];

#[test]
fn retired_lark_inputs_are_ignored_individually_and_together() {
    probe("unset", STAGING, STAGING_SECRETS, &[], "on");
    for &name in RETIRED_LARK_SWITCHES {
        assert!(prerequisites(name).is_none(), "{name} is retired");
        for value in ["true", "false", "", "TRUE", "1", "invalid"] {
            probe(name, STAGING, STAGING_SECRETS, &[(name, value)], "on");
        }
    }
    for value in ["true", "false", "", "TRUE", "1", "invalid"] {
        let overrides = RETIRED_LARK_SWITCHES.iter().map(|&name| (name, value));
        probe_with_env(value, STAGING, STAGING_SECRETS, overrides, "on");
    }
}

#[cfg(unix)]
#[test]
fn retired_lark_inputs_ignore_non_unicode_environment() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

    let bytes = OsStr::from_bytes(&[0xff]);
    for &name in RETIRED_LARK_SWITCHES {
        probe_with_env(name, STAGING, STAGING_SECRETS, [(name, bytes)], "on");
    }
    probe_with_env(
        "non-Unicode",
        STAGING,
        STAGING_SECRETS,
        RETIRED_LARK_SWITCHES.iter().map(|&name| (name, bytes)),
        "on",
    );
}

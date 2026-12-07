use super::{secrets, PROBE, PROBED};
use std::{
    ffi::{OsStr, OsString},
    process::Command,
};

pub(super) fn probe_with_env<'a, V: AsRef<OsStr>>(
    label: &str,
    base: &[(&str, &str)],
    secret_names: &[&str],
    overrides: impl IntoIterator<Item = (&'a str, V)>,
    mode: &str,
    llvm_profile: Option<OsString>,
) {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "config::graduated::tests::environment_probe",
            "--exact",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env_clear();
    if let Some(profile) = llvm_profile {
        command.env("LLVM_PROFILE_FILE", profile);
    }
    let output = command
        .envs(base.iter().copied())
        .envs(secrets(secret_names))
        .envs(overrides)
        .env(PROBE, mode)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains(PROBED),
        "{label}: {stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

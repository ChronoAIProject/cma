//! Exercise shutdown of the real Linux namespace init process.

#[cfg(target_os = "linux")]
#[test]
fn pid1_handles_term_during_startup() {
    use std::process::{Command, Stdio};

    let hosted = std::env::var_os("RUNNER_ENVIRONMENT").as_deref()
        == Some(std::ffi::OsStr::new("github-hosted"))
        && std::env::var_os("GITHUB_ACTIONS").as_deref() == Some(std::ffi::OsStr::new("true"));
    let mut test = Command::new("python3");
    test.args([
        "tests/pid1_startup_term.py",
        env!("CARGO_BIN_EXE_layer4-runtime"),
    ]);
    if hosted {
        // The hosted VM permits sudo for creating a PID namespace. The test
        // and its child run as the original user inside it.
        test.arg("--sudo-unshare");
    } else if !Command::new("unshare")
        .args(["--user", "--map-root-user", "--pid", "true"])
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
    {
        eprintln!("PID namespaces unavailable, checking the runtime as an ordinary child");
        test.arg("--ordinary-child");
    }
    assert!(test.status().expect("run the PID-namespace test").success());
}

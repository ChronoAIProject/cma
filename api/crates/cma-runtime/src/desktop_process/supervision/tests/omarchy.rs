use std::time::Duration;

use tokio::process::Command;

async fn run_checks(checks: &str) {
    let fixtures = include_str!("../../../../../layer4-runtime/src/omarchy/session_tests.py");
    let output = tokio::time::timeout(
        Duration::from_secs(20),
        Command::new("python3")
            .args([
                "-B",
                "-c",
                &format!("{fixtures}\n{checks}"),
                include_str!("../../../../../layer4-runtime/src/omarchy/session.sh"),
                include_str!("../../../../../layer4-runtime/src/omarchy/inner-session.sh"),
            ])
            .kill_on_drop(true)
            .output(),
    )
    .await
    .expect("Omarchy check exceeded 20 seconds")
    .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[tokio::test]
async fn waits_for_the_current_launchers_readiness_marker() {
    run_checks("launch_twice(*sys.argv[1:])").await;
}

#[tokio::test]
async fn installs_and_recovers_the_default_theme() {
    run_checks("test_default_theme_cold_and_recovery(*sys.argv[1:])").await;
}

#[tokio::test]
async fn preserves_owner_entries_during_recovery() {
    run_checks("test_owner_recovery(sys.argv[2])").await;
}

#[tokio::test]
async fn handles_theme_io_failures() {
    run_checks(include_str!(
        "../../../../../layer4-runtime/src/omarchy/theme_io_tests.py"
    ))
    .await;
}

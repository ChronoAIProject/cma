use super::*;
use std::future::{ready, Future};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, BufReader};
use tokio::sync::oneshot;

pub(crate) async fn child_with_open_output(
) -> (DesktopProcess, BufReader<tokio::process::ChildStdout>) {
    let mut command = Command::new("/bin/bash");
    command
        .args(["-c", "sleep 120 & echo started; wait"])
        .stdout(std::process::Stdio::piped());
    let mut desktop = DesktopProcess::spawn(command).unwrap();
    let mut output = BufReader::new(desktop.child.stdout.take().unwrap());
    let mut line = String::new();
    output.read_line(&mut line).await.unwrap();
    assert_eq!(line, "started\n");
    (desktop, output)
}

pub(crate) fn exiting_child(code: i32) -> DesktopProcess {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", &format!("exit {code}")]);
    DesktopProcess::spawn(command).unwrap()
}

pub(crate) async fn assert_child_output_closed(mut output: BufReader<tokio::process::ChildStdout>) {
    let mut rest = Vec::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        output.read_to_end(&mut rest),
    )
    .await
    .expect("desktop background child retained its output pipe")
    .unwrap();
}

#[tokio::test]
async fn dropping_desktop_closes_output_held_by_its_background_child() {
    let (desktop, output) = child_with_open_output().await;
    drop(desktop);
    assert_child_output_closed(output).await;
}

#[tokio::test]
async fn desktop_launch_failure_is_reported_by_the_background_service() {
    let missing_home =
        std::env::temp_dir().join(format!("desktop-missing-{}", uuid::Uuid::new_v4()));
    let mut config = RuntimeConfig::for_test(missing_home);
    for supervised in [false, true] {
        config.desktop_supervision_enabled = supervised;
        let desktop = DesktopSession::start(&config).unwrap();
        assert_eq!(desktop.status(), DesktopState::Starting);
        desktop
            .start_background_with_probe(std::time::Duration::from_secs(1), || async {
                panic!("desktop with an invalid working directory reached its probe")
            })
            .await;
        assert!(!tokio::time::timeout(
            std::time::Duration::from_secs(5),
            desktop.wait_initial_ready(),
        )
        .await
        .unwrap());
        assert_eq!(desktop.status(), DesktopState::Failed);
        #[cfg(target_os = "linux")]
        assert_eq!(desktop.live_process_identity(), None);
        desktop.shutdown().await;
    }
}

#[test]
fn shutdown_and_drop_refuse_queued_desktop_spawns() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(1)
        .build()
        .unwrap();
    runtime.block_on(async {
        for supervised in [false, true] {
            if supervised && !cfg!(target_os = "linux") {
                continue;
            }
            for drop_owner in [false, true] {
                queued_spawn_is_refused(supervised, drop_owner).await;
            }
        }
    });
}

async fn queued_spawn_is_refused(supervised: bool, drop_owner: bool) {
    let (occupied, started) = oneshot::channel();
    let (release, held) = std::sync::mpsc::channel();
    let occupant = tokio::task::spawn_blocking(move || {
        occupied.send(()).unwrap();
        held.recv_timeout(Duration::from_secs(5)).unwrap();
    });
    started.await.unwrap();

    let (submitted, queued) = oneshot::channel();
    let (observed, spawn_result) = oneshot::channel();
    let mut fixture = Some((submitted, observed));
    let launch = move |gate: DesktopLaunch| {
        let (submitted, observed) = fixture.take().expect("one launch");
        async move {
            let task = gate.submit(move |gate| {
                let mut command = Command::new("/bin/sleep");
                command.arg("120");
                let result = DesktopProcess::spawn_with_gate(command, true, gate);
                observed.send(matches!(result, Ok(None))).unwrap();
                result
            });
            submitted.send(()).unwrap();
            task.await.unwrap()
        }
    };
    let mut config = RuntimeConfig::for_test(std::env::temp_dir());
    config.desktop_supervision_enabled = supervised;
    let desktop = DesktopSession::start(&config).unwrap();
    match &desktop {
        DesktopSession::Legacy(legacy) => {
            legacy
                .start_with(Duration::from_secs(2), || ready(true), Some(launch))
                .await
        }
        #[cfg(target_os = "linux")]
        DesktopSession::Supervised(supervised) => {
            supervised.start_with(Duration::from_secs(2), launch).await
        }
    }
    tokio::time::timeout(Duration::from_secs(2), queued)
        .await
        .unwrap()
        .unwrap();
    if drop_owner {
        drop(desktop);
        release.send(()).unwrap();
    } else {
        let mut shutdown = std::pin::pin!(desktop.shutdown());
        poll_shutdown(&mut shutdown).await;
        release.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(2), shutdown)
            .await
            .unwrap();
    }
    occupant.await.unwrap();
    assert!(tokio::time::timeout(Duration::from_secs(2), spawn_result)
        .await
        .unwrap()
        .unwrap());
}

pub(super) async fn poll_shutdown(shutdown: &mut std::pin::Pin<&mut impl Future<Output = ()>>) {
    tokio::select! {
        biased;
        () = shutdown => panic!("shutdown completed before settling launch custody"),
        () = ready(()) => {}
    }
}

#[tokio::test]
async fn legacy_launcher_exit_invalidates_an_issued_generation() {
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", "read release"])
        .stdin(std::process::Stdio::piped());
    let mut child = DesktopProcess::spawn(command).unwrap();
    let stdin = child.child.stdin.take().unwrap();
    let desktop = legacy::LegacyDesktop::new(child);
    desktop
        .start_background_with_probe(Duration::from_secs(2), || ready(true))
        .await;
    assert!(desktop.wait_initial_ready().await);
    let generation = desktop.generation().unwrap();
    assert!(generation.active());
    drop(stdin);
    tokio::time::timeout(Duration::from_secs(2), generation.invalidated())
        .await
        .unwrap();
    assert!(!generation.active());
    assert_eq!(desktop.status(), DesktopState::Failed);
    assert!(!desktop.generation().err().unwrap().retryable);
    desktop.shutdown().await;
}

#[tokio::test]
async fn legacy_shutdown_after_spawn_invalidates_and_closes_child_output() {
    let (child, output) = child_with_open_output().await;
    let desktop = legacy::LegacyDesktop::new(child);
    desktop
        .start_background_with_probe(Duration::from_secs(2), || ready(true))
        .await;
    assert!(desktop.wait_initial_ready().await);
    let generation = desktop.generation().unwrap();
    desktop.shutdown().await;
    assert!(!generation.active());
    assert!(desktop.generation().is_err());
    assert_child_output_closed(output).await;
}

#[tokio::test]
async fn legacy_shutdown_drains_a_claimed_spawn_before_the_worker_returns() {
    let (spawned, output) = oneshot::channel();
    let (release, held) = std::sync::mpsc::channel();
    let desktop = legacy::LegacyDesktop::starting(RuntimeConfig::for_test(std::env::temp_dir()));
    desktop
        .start_with(
            Duration::from_secs(2),
            || ready(true),
            Some(move |gate: DesktopLaunch| async move {
                gate.submit(move |gate| {
                    let mut command = Command::new("/bin/sh");
                    command
                        .args(["-c", "sleep 120 & echo started; wait"])
                        .stdout(std::process::Stdio::piped());
                    let mut child = DesktopProcess::spawn_with_gate(command, true, gate)?
                        .expect("spawn was admitted before shutdown");
                    assert!(spawned
                        .send(BufReader::new(child.child.stdout.take().unwrap()))
                        .is_ok());
                    held.recv_timeout(Duration::from_secs(5)).unwrap();
                    Ok(Some(child))
                })
                .await
                .unwrap()
            }),
        )
        .await;
    let mut output = tokio::time::timeout(Duration::from_secs(2), output)
        .await
        .unwrap()
        .unwrap();
    let mut started = String::new();
    tokio::time::timeout(Duration::from_secs(2), output.read_line(&mut started))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(started, "started\n");
    let mut shutdown = std::pin::pin!(desktop.shutdown());
    poll_shutdown(&mut shutdown).await;
    release.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(2), shutdown)
        .await
        .unwrap();
    assert!(desktop.generation().is_err());
    assert_child_output_closed(output).await;
}

#[test]
fn desktop_supervision_requires_an_explicit_boolean() {
    let key = "CHRONO_RUNTIME_DESKTOP_SUPERVISION_ENABLED";
    let base = std::collections::BTreeMap::from([
        ("CHRONO_SANDBOX_ID".into(), "desktop-fixture".into()),
        ("CHRONO_RUNTIME_HOME".into(), "/home/cma".into()),
    ]);
    assert!(
        !RuntimeConfig::from_values(base.clone())
            .unwrap()
            .desktop_supervision_enabled
    );
    for (value, enabled) in [("false", false), ("true", true)] {
        let mut env = base.clone();
        env.insert(key.into(), value.into());
        assert_eq!(
            RuntimeConfig::from_values(env)
                .unwrap()
                .desktop_supervision_enabled,
            enabled
        );
    }
    for value in ["1", "TRUE", " true", ""] {
        let mut env = base.clone();
        env.insert(key.into(), value.into());
        assert!(RuntimeConfig::from_values(env).is_err());
    }
}

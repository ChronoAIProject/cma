use std::collections::BTreeMap;
use std::time::Duration;

use sha2::{Digest as _, Sha256};

use super::*;
use cma_runtime_wire::wire::v4::CommandPlan;

fn root(name: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!("cma-command-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn limits(timeout: Duration, output_limit: usize) -> CommandLimits {
    CommandLimits {
        timeout,
        total_timeout: timeout,
        output_limit,
    }
}

#[test]
fn requested_total_deadline_is_validated_and_retained() {
    let custom = CommandLimits::install(2, 3, 1_024).unwrap();
    assert_eq!(custom.timeout, Duration::from_secs(2));
    assert_eq!(custom.total_timeout, Duration::from_secs(3));
    for (command, total) in [(0, 1), (601, 1_800), (2, 1), (1, 1_801)] {
        assert!(CommandLimits::install(command, total, 1_024).is_err());
    }
}

#[tokio::test]
async fn total_deadline_stops_the_batch_before_a_later_side_effect() {
    let root = root("total-deadline");
    let error = run_shell_commands(
        &[
            "sleep 0.08".into(),
            "sleep 0.08".into(),
            "touch should-not-exist".into(),
        ],
        &root,
        &BTreeMap::new(),
        CommandLimits {
            timeout: Duration::from_millis(100),
            total_timeout: Duration::from_millis(120),
            output_limit: 1_024,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, "command_timeout");
    assert!(!root.join("should-not-exist").exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn shell_receipts_hash_both_bounded_streams() {
    let root = root("hashes");
    let receipts = run_shell_commands(
        &["printf stdout; printf stderr >&2".into()],
        &root,
        &BTreeMap::new(),
        limits(Duration::from_secs(2), 1024),
    )
    .await
    .unwrap();
    assert_eq!(receipts[0].index, 0);
    assert_eq!(receipts[0].stdout_sha256, hex(&Sha256::digest(b"stdout")));
    assert_eq!(receipts[0].stderr_sha256, hex(&Sha256::digest(b"stderr")));
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn first_failure_stops_later_commands_and_names_its_index_and_code() {
    let root = root("stop-first");
    let error = run_shell_commands(
        &[
            "true".into(),
            "exit 17".into(),
            "touch should-not-exist".into(),
        ],
        &root,
        &BTreeMap::new(),
        limits(Duration::from_secs(2), 1024),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, "command_failed");
    assert!(error.detail.contains("command 1"));
    assert!(error.detail.contains("code 17"));
    assert!(!root.join("should-not-exist").exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn output_and_time_are_hard_limits() {
    let root = root("bounds");
    let output = run_shell_commands(
        &["printf 12345".into()],
        &root,
        &BTreeMap::new(),
        limits(Duration::from_secs(2), 4),
    )
    .await
    .unwrap_err();
    assert_eq!(output.code, "command_output_limit");

    let timeout = run_shell_commands(
        &["sleep 5".into()],
        &root,
        &BTreeMap::new(),
        limits(Duration::from_millis(30), 1024),
    )
    .await
    .unwrap_err();
    assert_eq!(timeout.code, "command_timeout");
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn a_command_may_close_its_output_before_it_exits() {
    let root = root("closed-output");
    let receipts = run_shell_commands(
        &["exec 1>&-; exec 2>&-; sleep 0.05".into()],
        &root,
        &BTreeMap::new(),
        limits(Duration::from_secs(2), 1024),
    )
    .await
    .unwrap();
    assert_eq!(receipts[0].exit_code, 0);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn background_writer_is_killed_even_after_closing_its_output() {
    let root = root("background-writer");
    let error = run_shell_commands(
        &["(sleep 2; touch escaped) </dev/null >/dev/null 2>&1 &".into()],
        &root,
        &BTreeMap::new(),
        limits(Duration::from_secs(4), 1024),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, "command_left_processes");
    assert!(!root.join("escaped").exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn workspace_setup_uses_the_exact_admitted_stage() {
    let root = root("setup-stage");
    let config = crate::config::RuntimeConfig::for_test(root.clone());
    let operation = "a".repeat(64);
    let cwd = root
        .join(".cma/staging")
        .join(&operation)
        .join("checkout/project");
    std::fs::create_dir_all(&cwd).unwrap();
    let plan = CommandPlan {
        commands: vec!["touch setup-ran".into()],
        timeout_seconds: 1,
        total_timeout_seconds: 2,
        output_limit_bytes: 1024,
    };
    let error = run_workspace_setup(&config, &"b".repeat(64), &cwd, &plan)
        .await
        .unwrap_err();
    assert_eq!(error.code, "workspace_setup_path_invalid");
    assert!(!cwd.join("setup-ran").exists());
    assert_eq!(
        run_workspace_setup(&config, &operation, &cwd, &plan)
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(cwd.join("setup-ran").is_file());
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(target_os = "linux")]
fn setup_sibling() -> (tokio::process::Child, (i32, u64)) {
    let mut command = tokio::process::Command::new("/bin/sleep");
    command.arg("30").kill_on_drop(true);
    // SAFETY: the child calls only setsid before exec.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = command.spawn().unwrap();
    let pid = i32::try_from(child.id().unwrap()).unwrap();
    let identity = crate::writer_process::slot_process_group::capture_slot_leader(pid).unwrap();
    (child, identity)
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn cancelled_workspace_setup_joins_its_writers_and_preserves_a_sibling() {
    crate::writer_fence::SupervisorBoundary::install().unwrap();
    let root = root("cancelled-workspace");
    let config = crate::config::RuntimeConfig::for_test(root.clone());
    let operation = "e".repeat(64);
    let cwd = root
        .join(".cma/staging")
        .join(&operation)
        .join("checkout/project");
    std::fs::create_dir_all(&cwd).unwrap();
    let (mut sibling, identity) = setup_sibling();
    let plan = CommandPlan {
        commands: vec![
            "printf 'once\\n' >> runs; sleep 30 & child=$!; printf '%s %s' \"$$\" \"$child\" > writers; wait \"$child\"".into(),
        ],
        timeout_seconds: 30,
        total_timeout_seconds: 30,
        output_limit_bytes: 1024,
    };
    let (task_config, task_cwd, task_operation) = (config.clone(), cwd.clone(), operation.clone());
    let caller = tokio::spawn(async move {
        run_workspace_setup(&task_config, &task_operation, &task_cwd, &plan).await
    });
    let writers = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(value) = std::fs::read_to_string(cwd.join("writers")) {
                if value.split_whitespace().count() == 2 {
                    break value;
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    caller.abort();
    assert!(caller.await.unwrap_err().is_cancelled());
    tokio::time::timeout(
        Duration::from_secs(5),
        crate::install::join_workspace_setup_with_writers(
            &config,
            &operation,
            &cwd,
            std::future::ready(vec![identity]),
        ),
    )
    .await
    .unwrap()
    .unwrap();
    for pid in writers
        .split_whitespace()
        .map(|value| value.parse::<i32>().unwrap())
    {
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ESRCH)
        );
    }
    assert!(sibling.try_wait().unwrap().is_none());
    assert_eq!(std::fs::read(cwd.join("runs")).unwrap(), b"once\n");
    sibling.kill().await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn workspace_setup_refuses_finality_for_a_detached_writer() {
    let root = root("detached-setup");
    let config = crate::config::RuntimeConfig::for_test(root.clone());
    let operation = "d".repeat(64);
    let checkout = root
        .join(".cma/staging")
        .join(&operation)
        .join("checkout/project");
    std::fs::create_dir_all(&checkout).unwrap();
    let (mut sibling, identity) = setup_sibling();
    let plan = CommandPlan {
        commands: vec![r#"
setsid /bin/sh -c 'exec 3>held; cd /; printf "%s\n" "$$" >&3; exec /bin/sleep 30' </dev/null >/dev/null 2>&1 &
while [ ! -s held ]; do /bin/sleep 0.01; done
"#.into()],
        timeout_seconds: 5,
        total_timeout_seconds: 5,
        output_limit_bytes: 1024,
    };
    let result = crate::install::run_workspace_setup_with_writers(
        &config,
        &operation,
        &checkout,
        &plan,
        std::future::ready(vec![identity]),
    )
    .await;
    let pid = std::fs::read_to_string(checkout.join("held"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let was_alive = unsafe { libc::kill(pid, 0) } == 0;
    let recovery = join_workspace_setup(&config, &operation, &checkout).await;
    assert_eq!(unsafe { libc::kill(pid, libc::SIGKILL) }, 0);
    assert!(was_alive);
    assert!(sibling.try_wait().unwrap().is_none());
    assert_eq!(result.unwrap_err().code, "command_writer_unconfirmed");
    assert_eq!(recovery.unwrap_err().code, "command_writer_unconfirmed");
    sibling.kill().await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore = "run the test binary as PID 1 in a fresh Linux PID namespace with private procfs"]
async fn workspace_setup_finality_ignores_a_process_started_before_it() {
    assert_eq!(std::process::id(), 1, "test requires its own PID namespace");
    let root = root("preexisting-setup");
    let config = crate::config::RuntimeConfig::for_test(root.clone());
    let operation = "7".repeat(64);
    let checkout = root
        .join(".cma/staging")
        .join(&operation)
        .join("checkout/project");
    std::fs::create_dir_all(&checkout).unwrap();
    // Unattributed, like a daemon that an installation command left behind.
    let (mut daemon, _) = setup_sibling();
    let plan = CommandPlan {
        commands: vec!["touch setup-ran".into()],
        timeout_seconds: 5,
        total_timeout_seconds: 5,
        output_limit_bytes: 1024,
    };
    let result = run_workspace_setup(&config, &operation, &checkout, &plan).await;
    assert!(daemon.try_wait().unwrap().is_none());
    daemon.kill().await.unwrap();
    let receipts = result.expect("a process older than the setup is not its writer");
    assert_eq!(receipts.len(), 1);
    assert!(checkout.join("setup-ran").is_file());
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore = "run the test binary as PID 1 in a fresh Linux PID namespace with private procfs"]
async fn refused_setup_finality_is_joined_against_the_same_record() {
    assert_eq!(std::process::id(), 1, "test requires its own PID namespace");
    let root = root("refused-setup");
    let config = crate::config::RuntimeConfig::for_test(root.clone());
    let operation = "5".repeat(64);
    let checkout = root
        .join(".cma/staging")
        .join(&operation)
        .join("checkout/project");
    std::fs::create_dir_all(&checkout).unwrap();
    let (mut daemon, _) = setup_sibling();
    // The straggler outlives the two-second proof window, then exits.
    let plan = CommandPlan {
        commands: vec![r#"
setsid /bin/sh -c 'printf "%s" "$$" > straggler; exec /bin/sleep 4' </dev/null >/dev/null 2>&1 &
while [ ! -s straggler ]; do /bin/sleep 0.01; done
"#
        .into()],
        timeout_seconds: 5,
        total_timeout_seconds: 5,
        output_limit_bytes: 1024,
    };
    let refused = run_workspace_setup(&config, &operation, &checkout, &plan).await;
    assert_eq!(refused.unwrap_err().code, "command_writer_unconfirmed");
    let straggler: i32 = std::fs::read_to_string(checkout.join("straggler"))
        .unwrap()
        .parse()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while crate::writer_process::process_table()
            .unwrap()
            .get(&straggler)
            .is_some_and(|process| !matches!(process.state, 'Z' | 'X'))
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();

    let joined = join_workspace_setup(&config, &operation, &checkout).await;
    assert!(daemon.try_wait().unwrap().is_none());
    daemon.kill().await.unwrap();
    joined.expect("the join reuses the processes recorded before the setup");
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn recovered_setup_without_join_proof_preserves_a_writer_outside_its_checkout() {
    let root = root("unconfirmed-workspace");
    let config = crate::config::RuntimeConfig::for_test(root.clone());
    let operation = "f".repeat(64);
    let checkout = root
        .join(".cma/staging")
        .join(&operation)
        .join("checkout/project");
    std::fs::create_dir_all(&checkout).unwrap();
    let mut writer = tokio::process::Command::new("/bin/bash")
        .args(["-c", "exec 3>held; cd /; printf ready >&3; exec sleep 30"])
        .current_dir(&checkout)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut sibling = tokio::process::Command::new("/bin/sleep")
        .arg("30")
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while std::fs::read(checkout.join("held")).as_deref().ok() != Some(b"ready") {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();

    let error = join_workspace_setup(&config, &operation, &checkout)
        .await
        .unwrap_err();
    assert!(error.retryable);
    assert_eq!(error.code, "command_writer_unconfirmed");
    assert!(writer.try_wait().unwrap().is_none());
    assert!(sibling.try_wait().unwrap().is_none());
    assert!(checkout.join("held").is_file());
    writer.kill().await.unwrap();
    sibling.kill().await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn recovered_setup_accepts_proven_exit_in_the_runtime_namespace() {
    let root = root("late-setup-sibling");
    let config = crate::config::RuntimeConfig::for_test(root.clone());
    let operation = "9".repeat(64);
    let checkout = root
        .join(".cma/staging")
        .join(&operation)
        .join("checkout/project");
    std::fs::create_dir_all(&checkout).unwrap();
    let plan = CommandPlan {
        commands: vec![
            "touch setup-started; while [ ! -f setup-release ]; do sleep 0.01; done".into(),
        ],
        timeout_seconds: 5,
        total_timeout_seconds: 5,
        output_limit_bytes: 1024,
    };
    let (publish_sibling, sibling_identity) = tokio::sync::oneshot::channel();
    let task = crate::install::run_workspace_setup_with_writers(
        &config,
        &operation,
        &checkout,
        &plan,
        async { vec![sibling_identity.await.unwrap()] },
    );
    let launch = async {
        tokio::time::timeout(Duration::from_secs(3), async {
            while !checkout.join("setup-started").exists() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        let (sibling, identity) = setup_sibling();
        publish_sibling.send(identity).unwrap();
        std::fs::write(checkout.join("setup-release"), []).unwrap();
        (sibling, identity)
    };
    let (result, (mut sibling, identity)) = tokio::join!(task, launch);
    assert_eq!(result.unwrap().len(), 1);

    // The completed setup has left the live registry. Recover from namespace
    // evidence while the independently admitted sibling remains alive.
    let result = crate::install::join_workspace_setup_with_writers(
        &config,
        &operation,
        &checkout,
        std::future::ready(vec![identity]),
    )
    .await;
    if std::process::id() == 1 {
        result.unwrap();
    } else {
        assert_eq!(result.unwrap_err().code, "command_writer_unconfirmed");
    }
    assert!(sibling.try_wait().unwrap().is_none());
    sibling.kill().await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

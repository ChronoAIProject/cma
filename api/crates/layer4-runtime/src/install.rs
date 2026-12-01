use layer3_adapter::{wire::v4::CommandPlan, InstallReceipt, InstallRequest};

use crate::command::{run_shell_commands, CommandLimits};
use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::install_state::{self, InstallRecord, RecoveryState};

pub(crate) fn recover(config: &RuntimeConfig) -> Result<RecoveryState> {
    install_state::recover(config)
}

pub(crate) async fn run_bootstrap(
    config: &RuntimeConfig,
    operation: &str,
    plan: CommandPlan,
) -> Result<InstallReceipt> {
    let request = InstallRequest::with_timeouts(
        operation,
        plan.commands,
        plan.timeout_seconds,
        plan.total_timeout_seconds,
        plan.output_limit_bytes,
    );
    run(config, &request).await
}

pub(crate) async fn run(
    config: &RuntimeConfig,
    request: &InstallRequest,
) -> Result<InstallReceipt> {
    install_state::validate_request(request)?;
    let config = config.clone();
    let request = request.clone();
    tokio::spawn(async move { run_owned(&config, &request).await })
        .await
        .map_err(|error| {
            RuntimeError::unavailable(
                "install_task_failed",
                format!("installation task did not return: {error}"),
            )
        })?
}

async fn run_owned(config: &RuntimeConfig, request: &InstallRequest) -> Result<InstallReceipt> {
    if let Some(record) = install_state::load(config)? {
        return replay(request, record);
    }
    let started = InstallRecord::started(config, request);
    if !install_state::write_initial(config, &started)? {
        return replay(
            request,
            install_state::load(config)?.ok_or_else(|| {
                RuntimeError::unavailable(
                    "install_state_unavailable",
                    "installation state disappeared during admission",
                )
            })?,
        );
    }

    let limits = CommandLimits::install(
        request.timeout_seconds,
        request.total_timeout_seconds,
        request.output_limit_bytes,
    )?;
    let outcome = run_shell_commands(&request.commands, &config.home, &config.install_env, limits)
        .await
        .map(|commands| InstallReceipt {
            operation_id: request.operation_id.clone(),
            request_sha256: request.request_sha256.clone(),
            commands,
        });
    let terminal = match &outcome {
        Ok(receipt) => InstallRecord::completed(config, request, receipt.clone()),
        Err(error) if error.retryable => InstallRecord::indeterminate(config, request),
        Err(error) => InstallRecord::failed(config, request, error),
    };
    install_state::replace(config, &terminal)?;
    outcome
}

fn replay(request: &InstallRequest, record: InstallRecord) -> Result<InstallReceipt> {
    if record.install_request() != Some(request) {
        return Err(RuntimeError::rejected(
            if matches!(record, InstallRecord::Inherited { .. }) {
                "install_mode_conflict"
            } else {
                "install_replay_mismatch"
            },
            "ordinary installation does not match the admitted installation mode or request",
        ));
    }
    match record {
        InstallRecord::Started { .. } => Err(RuntimeError::unavailable(
            "install_in_progress",
            "the admitted installation has not recorded an outcome yet",
        )),
        InstallRecord::Completed { receipt, .. } => Ok(receipt),
        InstallRecord::Failed {
            code,
            detail,
            retryable,
            ..
        } => Err(RuntimeError::recorded(code, detail, retryable)),
        InstallRecord::Indeterminate { .. } => Err(RuntimeError::rejected(
            "install_outcome_unknown",
            "a prior installation stopped without recording its outcome",
        )),
        InstallRecord::Inherited { .. } => unreachable!("inherited mode was rejected above"),
    }
}

// Workspace setup has its own durable stage and the same bounded shell runner.
mod workspace_setup {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::{LazyLock, Mutex, MutexGuard};

    use layer3_adapter::{wire::v4::CommandPlan, CommandReceipt};
    use tokio::sync::watch;

    use crate::command::{command_join_error, run_shell_commands_until, CommandLimits};
    use crate::config::RuntimeConfig;
    use crate::failure::{Result, RuntimeError};

    #[derive(Clone)]
    struct Setup {
        cancel: watch::Sender<bool>,
        joined: watch::Receiver<Option<Result<()>>>,
    }

    type Setups = HashMap<PathBuf, Setup>;
    static SETUPS: LazyLock<Mutex<Setups>> = LazyLock::new(|| Mutex::new(HashMap::new()));

    fn setups() -> Result<MutexGuard<'static, Setups>> {
        SETUPS.lock().map_err(|_| command_join_error())
    }

    struct CancelSetup(watch::Sender<bool>);

    impl Drop for CancelSetup {
        fn drop(&mut self) {
            self.0.send_replace(true);
        }
    }

    pub(crate) async fn run_workspace_setup(
        config: &RuntimeConfig,
        operation: &str,
        cwd: &Path,
        plan: &CommandPlan,
    ) -> Result<Vec<CommandReceipt>> {
        validate_setup_directory(config, operation, cwd)?;
        if !crate::paths::path_is_directory(cwd) {
            return Err(invalid_setup_path());
        }
        let limits = CommandLimits::install(
            plan.timeout_seconds,
            plan.total_timeout_seconds,
            plan.output_limit_bytes,
        )?;
        let (cancel, mut cancelled) = watch::channel(false);
        let (settle, joined) = watch::channel(None);
        let caller = CancelSetup(cancel.clone());
        {
            let mut active = setups()?;
            if active.contains_key(cwd) {
                return Err(command_join_error());
            }
            active.insert(cwd.to_owned(), Setup { cancel, joined });
        }

        let commands = plan.commands.clone();
        let cwd = cwd.to_owned();
        let env = config.process_env.clone();
        let worker = tokio::spawn(async move {
            let cancellation = Box::pin(async move {
                let _ = cancelled.wait_for(|cancelled| *cancelled).await;
            });
            let result =
                run_shell_commands_until(&commands, &cwd, &env, limits, cancellation).await;
            // A retryable error can mean that joining the command failed. Keep its
            // refusal so the recovery caller cannot infer absence from the path.
            let finality = match &result {
                Err(error) if error.retryable => Err(error.clone()),
                _ => Ok(()),
            };
            if finality.is_ok() {
                let mut active = setups()?;
                settle.send_replace(Some(finality));
                active.remove(&cwd);
            } else {
                settle.send_replace(Some(finality));
            }
            result
        });
        let result = worker.await;
        // Cancellation is signaled if the caller drops while the worker joins.
        drop(caller);
        result.map_err(|_| command_join_error())?
    }

    pub(crate) async fn join_workspace_setup(
        config: &RuntimeConfig,
        operation: &str,
        cwd: &Path,
    ) -> Result<()> {
        validate_setup_directory(config, operation, cwd)?;
        let active = setups()?.get(cwd).cloned();
        if let Some(mut active) = active {
            active.cancel.send_replace(true);
            return active
                .joined
                .wait_for(Option::is_some)
                .await
                .map_err(|_| command_join_error())?
                .clone()
                .ok_or_else(command_join_error)?;
        }
        #[cfg(target_os = "linux")]
        {
            let cwd = cwd.to_owned();
            tokio::task::spawn_blocking(move || require_setup_writer_absent(&cwd))
                .await
                .map_err(|_| command_join_error())??;
        }
        Ok(())
    }

    fn validate_setup_directory(config: &RuntimeConfig, operation: &str, cwd: &Path) -> Result<()> {
        let checkout = config
            .home
            .join(".cma/staging")
            .join(operation)
            .join("checkout");
        let name = cwd.file_name().and_then(|name| name.to_str());
        if operation.len() != 64
            || !operation
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || cwd.parent() != Some(checkout.as_path())
            || name.is_none_or(|name| crate::paths::safe_component(name, "workspace name").is_err())
        {
            return Err(invalid_setup_path());
        }
        Ok(())
    }

    fn invalid_setup_path() -> RuntimeError {
        RuntimeError::rejected(
            "workspace_setup_path_invalid",
            "workspace setup must use the admitted staging checkout",
        )
    }

    #[cfg(target_os = "linux")]
    fn require_setup_writer_absent(cwd: &Path) -> Result<()> {
        let processes = crate::writer_process::process_table().map_err(|error| {
            tracing::warn!(%error, "could not inspect workspace setup writers");
            command_join_error()
        })?;
        for (pid, process) in processes {
            if matches!(process.state, 'Z' | 'X') {
                continue;
            }
            match std::fs::read_link(format!("/proc/{pid}/cwd")) {
                Ok(path) if path.starts_with(cwd) => return Err(command_join_error()),
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    tracing::warn!(pid, %error, "could not inspect a process working directory");
                    return Err(command_join_error());
                }
            }
        }
        Ok(())
    }
}

pub(crate) use workspace_setup::{join_workspace_setup, run_workspace_setup};

#[cfg(test)]
#[path = "install_tests.rs"]
mod tests;

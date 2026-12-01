use layer3_adapter::{wire::v4::CommandPlan, CommandReceipt};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::command::{run_shell_commands, CommandLimits};
use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::install_state::{self, InstallRecord, RecoveryState};

/// Execution identity stored in the durable installation record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InstallIntent {
    pub(crate) operation_id: String,
    pub(crate) request_sha256: String,
    #[serde(default)]
    pub(crate) commands: Vec<String>,
    #[serde(rename = "timeout_s")]
    pub(crate) timeout_seconds: u64,
    #[serde(rename = "total_timeout_s")]
    pub(crate) total_timeout_seconds: u64,
    #[serde(rename = "output_limit")]
    pub(crate) output_limit_bytes: u32,
}

impl InstallIntent {
    pub(crate) fn from_plan(operation_id: impl Into<String>, plan: CommandPlan) -> Self {
        let mut intent = Self {
            operation_id: operation_id.into(),
            request_sha256: String::new(),
            commands: plan.commands,
            timeout_seconds: plan.timeout_seconds,
            total_timeout_seconds: plan.total_timeout_seconds,
            output_limit_bytes: plan.output_limit_bytes,
        };
        intent.request_sha256 = intent.computed_sha256();
        intent
    }

    #[cfg(test)]
    pub(crate) fn new(operation_id: impl Into<String>, commands: Vec<String>) -> Self {
        Self::from_plan(
            operation_id,
            CommandPlan {
                commands,
                timeout_seconds: layer3_adapter::DEFAULT_COMMAND_TIMEOUT_SECONDS,
                total_timeout_seconds: layer3_adapter::DEFAULT_TOTAL_TIMEOUT_SECONDS,
                output_limit_bytes: layer3_adapter::DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES,
            },
        )
    }

    fn computed_sha256(&self) -> String {
        let mut digest = Sha256::new();
        digest.update(b"chrono.install.request.v2\0");
        digest.update(self.timeout_seconds.to_be_bytes());
        digest.update(self.total_timeout_seconds.to_be_bytes());
        digest.update(self.output_limit_bytes.to_be_bytes());
        digest.update(
            u32::try_from(self.commands.len())
                .unwrap_or(u32::MAX)
                .to_be_bytes(),
        );
        for command in &self.commands {
            digest.update(
                u32::try_from(command.len())
                    .unwrap_or(u32::MAX)
                    .to_be_bytes(),
            );
            digest.update(command.as_bytes());
        }
        crate::command::hex(&digest.finalize())
    }

    pub(crate) fn has_valid_sha256(&self) -> bool {
        self.request_sha256 == self.computed_sha256()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InstallCompletion {
    pub(crate) operation_id: String,
    pub(crate) request_sha256: String,
    #[serde(default)]
    pub(crate) commands: Vec<CommandReceipt>,
}

/// Historical installation proof retained in previously published home records.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InheritedInstallProof {
    pub(crate) operation_id: String,
    pub(crate) request_sha256: String,
    pub(crate) restore_request_sha256: String,
    pub(crate) installation_inherited: bool,
}

pub(crate) fn recover(config: &RuntimeConfig) -> Result<RecoveryState> {
    install_state::recover(config)
}

pub(crate) async fn run_bootstrap(
    config: &RuntimeConfig,
    operation: &str,
    plan: CommandPlan,
) -> Result<InstallCompletion> {
    let request = InstallIntent::from_plan(operation, plan);
    run(config, &request).await
}

pub(crate) async fn run(
    config: &RuntimeConfig,
    request: &InstallIntent,
) -> Result<InstallCompletion> {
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

async fn run_owned(config: &RuntimeConfig, request: &InstallIntent) -> Result<InstallCompletion> {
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
        .map(|commands| InstallCompletion {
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

fn replay(request: &InstallIntent, record: InstallRecord) -> Result<InstallCompletion> {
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
    #[cfg(target_os = "linux")]
    use std::collections::BTreeMap;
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
        let proof = SetupProcesses::before_launch(!plan.commands.is_empty())?;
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
                _ => proof.confirm().await,
            };
            settle.send_replace(Some(finality.clone()));
            if result.is_ok() || finality.is_err() {
                setups()?.remove(&cwd);
            }
            finality?;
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
            let outcome = active
                .joined
                .wait_for(Option::is_some)
                .await
                .map_err(|_| command_join_error())?
                .clone()
                .ok_or_else(command_join_error)?;
            if outcome.is_ok() {
                setups()?.remove(cwd);
            }
            return outcome;
        }
        // Only the serving runtime can assert absence in its complete writer
        // namespace. Repository files never grant authority to discard.
        #[cfg(target_os = "linux")]
        if std::process::id() == 1 {
            return crate::writer_process::verify_slot_namespace_absence(&[])
                .await
                .map_err(process_proof_error);
        }
        Err(command_join_error())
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

    struct SetupProcesses {
        #[cfg(target_os = "linux")]
        baseline: Option<BTreeMap<i32, u64>>,
    }

    impl SetupProcesses {
        fn before_launch(has_commands: bool) -> Result<Self> {
            #[cfg(target_os = "linux")]
            {
                Ok(Self {
                    baseline: has_commands.then(live_processes).transpose()?,
                })
            }
            #[cfg(not(target_os = "linux"))]
            {
                if has_commands {
                    return Err(command_join_error());
                }
                Ok(Self {})
            }
        }

        async fn confirm(self) -> Result<()> {
            #[cfg(target_os = "linux")]
            if let Some(baseline) = self.baseline {
                tokio::task::spawn_blocking(move || {
                    require_no_new_processes(&baseline)?;
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    require_no_new_processes(&baseline)
                })
                .await
                .map_err(|_| command_join_error())??;
            }
            Ok(())
        }
    }

    #[cfg(target_os = "linux")]
    fn require_no_new_processes(baseline: &BTreeMap<i32, u64>) -> Result<()> {
        if live_processes()?
            .into_iter()
            .any(|(pid, started)| baseline.get(&pid) != Some(&started))
        {
            return Err(command_join_error());
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    fn live_processes() -> Result<BTreeMap<i32, u64>> {
        Ok(crate::writer_process::process_table()
            .map_err(process_proof_error)?
            .into_iter()
            .filter(|(_, process)| !matches!(process.state, 'Z' | 'X'))
            .map(|(pid, process)| (pid, process.started))
            .collect())
    }

    #[cfg(target_os = "linux")]
    fn process_proof_error(error: String) -> RuntimeError {
        tracing::warn!(%error, "could not establish workspace setup writer finality");
        command_join_error()
    }
}

pub(crate) use workspace_setup::{join_workspace_setup, run_workspace_setup};

#[cfg(test)]
#[path = "install_tests.rs"]
mod tests;

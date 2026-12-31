use cma_runtime_wire::runtime::CommandReceipt;
use cma_runtime_wire::wire::v4::CommandPlan;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::command::{run_shell_commands, CommandLimits};
use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::install_state::{self, InstallRecord, RecoveryState};
use cma_runtime::admission::{install_dispatch, InstallAction, InstallEvent};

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
                timeout_seconds: cma_runtime_wire::runtime::DEFAULT_COMMAND_TIMEOUT_SECONDS,
                total_timeout_seconds: cma_runtime_wire::runtime::DEFAULT_TOTAL_TIMEOUT_SECONDS,
                output_limit_bytes: cma_runtime_wire::runtime::DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES,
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

    // formal: core — Compare the retained digest and exact digest of the observed command plan. | install_request_digest_matches
    pub(crate) fn has_valid_sha256(&self) -> bool {
        cma_runtime::install_replay_plan::install_request_digest_matches(
            self.request_sha256.as_bytes(),
            self.computed_sha256().as_bytes(),
        )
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
    let retained = install_state::load(config)?;
    let event = match &retained {
        Some(_) => InstallEvent::Existing,
        None => InstallEvent::Absent,
    };
    match (install_dispatch(event), retained) {
        (InstallAction::Replay, Some(record)) => return replay(request, record),
        (InstallAction::TryCreate, None) => {}
        _ => unreachable!("admission must agree with the existing record"),
    }
    let started = InstallRecord::started(config, request);
    let admitted = install_state::write_initial(config, &started)?;
    if install_dispatch(InstallEvent::Admission(admitted)) != InstallAction::Execute {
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
    let action = install_dispatch(InstallEvent::Execution(
        outcome
            .as_ref()
            .map(|_| ())
            .map_err(|error| error.retryable),
    ));
    let terminal = match (action, &outcome) {
        (InstallAction::WriteCompleted, Ok(receipt)) => {
            InstallRecord::completed(config, request, receipt.clone())
        }
        (InstallAction::WriteIndeterminate, Err(_)) => {
            InstallRecord::indeterminate(config, request)
        }
        (InstallAction::WriteFailed, Err(error)) => InstallRecord::failed(config, request, error),
        _ => unreachable!("execution selects its terminal record"),
    };
    install_state::replace(config, &terminal)?;
    outcome
}

fn replay(request: &InstallIntent, record: InstallRecord) -> Result<InstallCompletion> {
    let action = install_dispatch(InstallEvent::Replay(
        record.phase(),
        record.install_request() == Some(request),
    ));
    match (action, record) {
        (InstallAction::ModeConflict | InstallAction::Mismatch, _) => Err(RuntimeError::rejected(
            if action == InstallAction::ModeConflict {
                "install_mode_conflict"
            } else {
                "install_replay_mismatch"
            },
            "ordinary installation does not match the admitted installation mode or request",
        )),
        (InstallAction::InProgress, _) => Err(RuntimeError::unavailable(
            "install_in_progress",
            "the admitted installation has not recorded an outcome yet",
        )),
        (InstallAction::ReturnReceipt, InstallRecord::Completed { receipt, .. }) => Ok(receipt),
        (
            InstallAction::ReturnFailure,
            InstallRecord::Failed {
                code,
                detail,
                retryable,
                ..
            },
        ) => Err(RuntimeError::recorded(code, detail, retryable)),
        (InstallAction::Unknown, _) => Err(RuntimeError::rejected(
            "install_outcome_unknown",
            "a prior installation stopped without recording its outcome",
        )),
        _ => unreachable!("replay action matches its durable record"),
    }
}

// Workspace setup has its own durable stage and the same bounded shell runner.
mod workspace_setup {
    use std::collections::{BTreeSet, HashMap};
    use std::future::Future;
    use std::path::{Path, PathBuf};
    use std::sync::{LazyLock, Mutex, MutexGuard};

    use cma_runtime_wire::runtime::CommandReceipt;
    use cma_runtime_wire::wire::v4::CommandPlan;
    use tokio::sync::watch;

    use crate::command::{command_join_error, run_shell_commands_until, CommandLimits};
    use crate::config::RuntimeConfig;
    use crate::failure::{Result, RuntimeError};

    #[derive(Clone)]
    struct Setup {
        cancel: watch::Sender<bool>,
        joined: watch::Receiver<Option<Result<()>>>,
        /// Process identities recorded before the first command; absent without commands.
        preexisting: Option<BTreeSet<(i32, u64)>>,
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

    #[cfg(test)]
    pub(crate) async fn run_workspace_setup(
        config: &RuntimeConfig,
        operation: &str,
        cwd: &Path,
        plan: &CommandPlan,
    ) -> Result<Vec<CommandReceipt>> {
        run_workspace_setup_with_writers(
            config,
            operation,
            cwd,
            plan,
            std::future::ready(Vec::new()),
        )
        .await
    }

    pub(crate) async fn run_workspace_setup_with_writers(
        config: &RuntimeConfig,
        operation: &str,
        cwd: &Path,
        plan: &CommandPlan,
        siblings: impl Future<Output = Vec<(i32, u64)>>,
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
        let preexisting = (!plan.commands.is_empty()).then(live_processes);
        {
            let mut active = setups()?;
            if active.contains_key(cwd) {
                return Err(command_join_error());
            }
            active.insert(
                cwd.to_owned(),
                Setup {
                    cancel,
                    joined,
                    preexisting: preexisting.clone(),
                },
            );
        }

        let commands = plan.commands.clone();
        let worker_dir = cwd.to_owned();
        let env = config.process_env.clone();
        let worker = tokio::spawn(async move {
            let cancellation = Box::pin(async move {
                let _ = cancelled.wait_for(|cancelled| *cancelled).await;
            });
            let result =
                run_shell_commands_until(&commands, &worker_dir, &env, limits, cancellation).await;
            let session_join = match &result {
                Err(error) if error.retryable => Err(error.clone()),
                _ => Ok(()),
            };
            settle.send_replace(Some(session_join));
            result
        });
        let result = worker.await.map_err(|_| command_join_error())?;
        // Dropping the caller during execution still signals cancellation.
        drop(caller);

        if result.as_ref().is_err_and(|error| !error.retryable) {
            // A4 will call the explicit join before discarding this checkout.
            return result;
        }
        let finality = match (&result, &preexisting) {
            (Ok(_), Some(preexisting)) if cfg!(target_os = "linux") => {
                verify_siblings(siblings, preexisting).await
            }
            _ => Ok(()),
        };
        // A refused proof keeps the record so that the join reuses its snapshot.
        finality?;
        setups()?.remove(cwd);
        result
    }

    #[cfg(test)]
    pub(crate) async fn join_workspace_setup(
        config: &RuntimeConfig,
        operation: &str,
        cwd: &Path,
    ) -> Result<()> {
        join_workspace_setup_with_writers(config, operation, cwd, std::future::ready(Vec::new()))
            .await
    }

    pub(crate) async fn join_workspace_setup_with_writers(
        config: &RuntimeConfig,
        operation: &str,
        cwd: &Path,
        siblings: impl Future<Output = Vec<(i32, u64)>>,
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
            outcome?;
            if let Some(preexisting) = &active.preexisting {
                verify_siblings(siblings, preexisting).await?;
            }
            setups()?.remove(cwd);
            return Ok(());
        }
        // A restarted runtime can prove absence only inside the PID namespace
        // it owns, using sibling identities established by its supervisor.
        if std::process::id() == 1 {
            return verify_siblings(siblings, &BTreeSet::new()).await;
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

    /// Runs after the durable setup marker, so it cannot fail. A process it
    /// could not record is not exempt from the later proof.
    fn live_processes() -> BTreeSet<(i32, u64)> {
        #[cfg(target_os = "linux")]
        {
            match crate::writer_process::process_table() {
                Ok(table) => table
                    .into_iter()
                    .map(|(pid, process)| (pid, process.started))
                    .collect(),
                Err(error) => {
                    tracing::warn!(%error, "could not record processes before workspace setup");
                    BTreeSet::new()
                }
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            BTreeSet::new()
        }
    }

    async fn verify_siblings(
        siblings: impl Future<Output = Vec<(i32, u64)>>,
        preexisting: &BTreeSet<(i32, u64)>,
    ) -> Result<()> {
        #[cfg(target_os = "linux")]
        {
            let siblings = siblings.await;
            crate::writer_process::verify_slot_namespace_absence(&siblings, preexisting)
                .await
                .map_err(|error| {
                    tracing::warn!(%error, "could not establish workspace setup writer finality");
                    command_join_error()
                })
        }
        #[cfg(not(target_os = "linux"))]
        {
            drop(siblings);
            let _ = preexisting;
            Err(command_join_error())
        }
    }
}

#[cfg(test)]
pub(crate) use workspace_setup::{join_workspace_setup, run_workspace_setup};
pub(crate) use workspace_setup::{
    join_workspace_setup_with_writers, run_workspace_setup_with_writers,
};

#[cfg(test)]
#[path = "install_tests.rs"]
mod tests;

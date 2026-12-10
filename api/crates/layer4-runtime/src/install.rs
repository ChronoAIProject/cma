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
    use std::collections::HashMap;
    use std::future::Future;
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
        has_commands: bool,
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

    tokio::task_local! {
        static MATERIALIZATION_CANCEL: watch::Receiver<bool>;
    }

    pub(crate) fn is_materializing() -> bool {
        MATERIALIZATION_CANCEL.try_with(|_| ()).is_ok()
    }

    pub(crate) fn check_materialization() -> Result<()> {
        if MATERIALIZATION_CANCEL
            .try_with(|stop| *stop.borrow())
            .unwrap_or(false)
        {
            return Err(materialization_interrupted());
        }
        Ok(())
    }

    pub(crate) async fn source_read<T>(read: impl Future<Output = Result<T>>) -> Result<T> {
        tokio::select! {
            biased;
            () = materialization_cancelled() => Err(materialization_interrupted()),
            result = read => result,
        }
    }

    pub(crate) async fn materialization_cancelled() {
        match MATERIALIZATION_CANCEL.try_with(Clone::clone) {
            Ok(mut stop) => {
                let _ = stop.wait_for(|cancel| *cancel).await;
            }
            Err(_) => std::future::pending().await,
        }
    }

    pub(crate) fn materialization_interrupted() -> RuntimeError {
        RuntimeError::unavailable(
            "workspace_cleanup_unconfirmed",
            "private source writer was cancelled",
        )
    }

    fn register_writer(
        cwd: &Path,
        has_commands: bool,
    ) -> Result<(
        CancelSetup,
        watch::Receiver<bool>,
        watch::Sender<Option<Result<()>>>,
    )> {
        let (cancel, cancelled) = watch::channel(false);
        let (settle, joined) = watch::channel(None);
        let caller = CancelSetup(cancel.clone());
        let mut active = setups()?;
        if active.contains_key(cwd) {
            return Err(command_join_error());
        }
        active.insert(
            cwd.to_owned(),
            Setup {
                cancel,
                joined,
                has_commands,
            },
        );
        Ok((caller, cancelled, settle))
    }

    /// A cancelled HTTP effect can release its permit while its owned source
    /// task finishes draining. The next owner joins this entry before a move.
    pub(crate) async fn materialize(
        config: &RuntimeConfig,
        root: &Path,
        request: layer3_adapter::WorkspaceRequest,
    ) -> Result<layer3_adapter::WorkspaceReceipt> {
        let cwd = root.join(&request.name);
        validate_setup_directory(config, &request.operation_id, &cwd)?;
        let (caller, cancelled, settled) = register_writer(&cwd, false)?;
        let root = root.to_owned();
        let config = config.clone();
        let worker = tokio::spawn(MATERIALIZATION_CANCEL.scope(cancelled, async move {
            use layer3_adapter::WorkspaceSource;
            let result = match request.source {
                WorkspaceSource::RepositorySnapshot { .. }
                | WorkspaceSource::PublicRepositorySnapshot { .. } => {
                    crate::repository_snapshot::prepare(&config, &root, &request).await
                }
                _ => {
                    crate::workspace_source::prepare(&root, config.allow_local_git, &request).await
                }
            };
            let finality = match &result {
                Err(error) if error.code == "command_writer_unconfirmed" => Err(error.clone()),
                _ => Ok(()),
            };
            settled.send_replace(Some(finality));
            result
        }));
        let result = worker.await.unwrap_or_else(|_| Err(command_join_error()));
        drop(caller);
        match result {
            Err(error) if error.code == "command_writer_unconfirmed" => Err(
                RuntimeError::unavailable("workspace_cleanup_unconfirmed", error.detail),
            ),
            result => {
                setups()?.remove(&cwd);
                result
            }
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
        let has_commands = !plan.commands.is_empty();
        let (caller, mut cancelled, settle) = register_writer(cwd, has_commands)?;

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
        let finality = match &result {
            Ok(_) if has_commands && cfg!(target_os = "linux") => verify_siblings(siblings).await,
            _ => Ok(()),
        };
        setups()?.remove(cwd);
        finality?;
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
            #[cfg(all(test, target_os = "linux"))]
            crate::workspace_source::tests::incomplete_checkout::joining_writer(cwd);
            let outcome = active
                .joined
                .wait_for(Option::is_some)
                .await
                .map_err(|_| command_join_error())?
                .clone()
                .ok_or_else(command_join_error)?;
            // A settled source task may have lost its session proof (for example,
            // a process-table read failed). PID 1 can independently prove absence.
            if outcome.is_err() && !active.has_commands && std::process::id() == 1 {
                verify_siblings(siblings).await?;
            } else {
                outcome?;
                if active.has_commands {
                    verify_siblings(siblings).await?;
                }
            }
            setups()?.remove(cwd);
            return Ok(());
        }
        // A restarted runtime can prove absence only inside the PID namespace
        // it owns, using sibling identities established by its supervisor.
        if std::process::id() == 1 {
            return verify_siblings(siblings).await;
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

    async fn verify_siblings(siblings: impl Future<Output = Vec<(i32, u64)>>) -> Result<()> {
        #[cfg(target_os = "linux")]
        {
            let siblings = siblings.await;
            crate::writer_process::verify_slot_namespace_absence(&siblings)
                .await
                .map_err(|error| {
                    tracing::warn!(%error, "could not establish workspace setup writer finality");
                    command_join_error()
                })
        }
        #[cfg(not(target_os = "linux"))]
        {
            drop(siblings);
            Err(command_join_error())
        }
    }
}

pub(crate) use workspace_setup::{
    check_materialization, is_materializing, join_workspace_setup_with_writers,
    materialization_cancelled, materialization_interrupted, materialize,
    run_workspace_setup_with_writers, source_read,
};
#[cfg(test)]
pub(crate) use workspace_setup::{join_workspace_setup, run_workspace_setup};

#[cfg(test)]
#[path = "install_tests.rs"]
mod tests;

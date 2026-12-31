use cma_runtime_wire::byte_sink::{append_u32, append_u64, field_u32, ByteSink};
use cma_runtime_wire::runtime::CommandReceipt;
use cma_runtime_wire::wire::v4::CommandPlan;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::command::{run_shell_commands, CommandLimits};
use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::install_state::{self, InstallRecord, RecoveryState};
use cma_runtime::admission::{install_dispatch, InstallAction, InstallEvent};
use cma_runtime::install_replay_plan::{
    install_begin, install_execution, install_hash_header, ordinary_install_replay,
    InstallBegin, InstallExecution, InstallHashField,
};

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
    // formal: core — Copy the supplied plan fields and attach their checked digest. | install_replay_plan::install_hash_header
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

    // formal: core — Stream the checked installation header and every original framed command to sha2. | install_replay_plan::install_hash_header
    fn computed_sha256(&self) -> String {
        let mut digest = Sha256::new();
        for field in install_hash_header(
            self.timeout_seconds,
            self.total_timeout_seconds,
            self.output_limit_bytes,
            self.commands.len(),
        ) {
            match field {
                InstallHashField::Domain(bytes) => digest.append(bytes),
                InstallHashField::Long(value) => append_u64(&mut digest, value),
                InstallHashField::Short(value) => append_u32(&mut digest, value),
            }
        }
        for command in &self.commands {
            field_u32(&mut digest, command);
        }
        cma_runtime_wire::byte_sink::digest_hex(&digest.finalize().into())
    }

    // formal: core — Compare the retained digest and exact digest of the observed command plan. | install_replay_plan::install_request_digest_matches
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

// formal: core — Forward the Runtime configuration to the checked journal recovery. | install_state_rules::install_recovery
pub(crate) fn recover(config: &RuntimeConfig) -> Result<RecoveryState> {
    install_state::recover(config)
}

// formal: core — Bind the supplied bootstrap plan to its operation before ordinary installation admission. | install_replay_plan::install_operation_id_allowed
pub(crate) async fn run_bootstrap(
    config: &RuntimeConfig,
    operation: &str,
    plan: CommandPlan,
) -> Result<InstallCompletion> {
    let request = InstallIntent::from_plan(operation, plan);
    run(config, &request).await
}

// formal: core — Validate the exact installation request before starting the detached worker. | install_replay_plan::install_operation_id_allowed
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

// formal: core — Claim before execution, persist the checked terminal disposition, then return the original result. | install_replay_plan::install_execution
async fn run_owned(config: &RuntimeConfig, request: &InstallIntent) -> Result<InstallCompletion> {
    match install_begin(install_state::load(config)?) {
        InstallBegin::Replay(record) => return replay(request, record),
        InstallBegin::Claim => {}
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
    let terminal = match install_execution(outcome.as_ref().map_err(|error| (error, error.retryable))) {
        InstallExecution::Completed(receipt) => InstallRecord::completed(config, request, receipt.clone()),
        InstallExecution::Indeterminate => InstallRecord::indeterminate(config, request),
        InstallExecution::Failed(error) => InstallRecord::failed(config, request, error),
    };
    install_state::replace(config, &terminal)?;
    outcome
}

// formal: core — Check the retained execution identity and apply the exact replay phase outcome. | install_replay_plan::ordinary_install_replay
fn replay(request: &InstallIntent, record: InstallRecord) -> Result<InstallCompletion> {
    let action = ordinary_install_replay(
        record.phase(),
        record.install_request().map(install_state::request_view),
        install_state::request_view(request),
    );
    match (action, record) {
        (InstallAction::ModeConflict, _) => Err(RuntimeError::rejected(
            "install_mode_conflict",
            "ordinary installation does not match the admitted installation mode or request",
        )),
        (InstallAction::Mismatch, _) => Err(RuntimeError::rejected(
            "install_replay_mismatch",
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

    use cma_runtime::install_replay_plan::{
        detached_setup_join, setup_checkout_scope, setup_finish, setup_namespace_inputs,
        setup_registry_admits, setup_snapshot_needed, setup_worker_finality, SetupFinish, SetupResult,
    };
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

    // formal: no decision — Acquire the setup registry lock and attach the fixed poisoning refusal.
    fn setups() -> Result<MutexGuard<'static, Setups>> {
        SETUPS.lock().map_err(|_| command_join_error())
    }

    struct CancelSetup(watch::Sender<bool>);

    impl Drop for CancelSetup {
        // formal: no decision — Signal cancellation for the stored setup handle.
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

    // formal: core — Apply checked setup finality and retain the exact cancellation and process observation. | install_replay_plan::setup_finish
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
        let preexisting = setup_snapshot_needed(plan.commands.len()).then(live_processes);
        {
            let mut active = setups()?;
            if !setup_registry_admits(active.get(cwd)) {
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
            let session_join = setup_worker_finality(
                result.as_ref().map(|_| ()).map_err(|error| (error, error.retryable)),
            ).map_err(Clone::clone);
            settle.send_replace(Some(session_join));
            result
        });
        let result = worker.await.map_err(|_| command_join_error())?;
        // Dropping the caller during execution still signals cancellation.
        drop(caller);

        let outcome = match &result {
            Ok(_) => SetupResult::Completed,
            Err(error) if error.retryable => SetupResult::RetryableFailure,
            Err(_) => SetupResult::TerminalFailure,
        };
        match setup_finish(outcome, cfg!(target_os = "linux"), preexisting.as_ref()) {
            SetupFinish::WaitForExplicitJoin => return result,
            SetupFinish::CheckSiblingProcesses(preexisting) => {
                // Keep the setup record when finality is refused.
                verify_siblings(siblings, preexisting).await?;
            }
            SetupFinish::RemoveActive => {}
        }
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

    // formal: core — Join live setup evidence or apply the checked detached namespace admission. | install_replay_plan::detached_setup_join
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
        if detached_setup_join(std::process::id()) {
            return verify_siblings(siblings, &BTreeSet::new()).await;
        }
        Err(command_join_error())
    }

    // formal: core — Project the actual setup path and enforce the exact staged checkout scope. | install_replay_plan::setup_checkout_scope
    fn validate_setup_directory(config: &RuntimeConfig, operation: &str, cwd: &Path) -> Result<()> {
        let checkout = config
            .home
            .join(".cma/staging")
            .join(operation)
            .join("checkout");
        let name = cwd.file_name().and_then(|name| name.to_str()).map(str::as_bytes);
        let parent = cwd.parent().map(crate::paths::path_parts);
        let checkout = crate::paths::path_parts(&checkout);
        if !setup_checkout_scope(operation.as_bytes(), parent.as_deref(), &checkout, name) {
            return Err(invalid_setup_path());
        }
        Ok(())
    }

    // formal: no decision — Construct the fixed setup path refusal.
    fn invalid_setup_path() -> RuntimeError {
        RuntimeError::rejected(
            "workspace_setup_path_invalid",
            "workspace setup must use the admitted staging checkout",
        )
    }

    /// Runs after the durable setup marker, so it cannot fail. A process it
    /// could not record is not exempt from the later proof.
    // formal: core — Retain the observed process identities or log a failed snapshot without exemptions. | install_replay_plan::setup_process_snapshot
    fn live_processes() -> BTreeSet<(i32, u64)> {
        #[cfg(target_os = "linux")]
        {
            use cma_runtime::install_replay_plan::setup_process_snapshot;
            let (table, error) = setup_process_snapshot(
                crate::writer_process::process_table(),
                Default::default(),
            );
            if let Some(error) = error {
                tracing::warn!(%error, "could not record processes before workspace setup");
            }
            table
                .into_iter()
                .map(|(pid, process)| (pid, process.started))
                .collect()
        }
        #[cfg(not(target_os = "linux"))]
        {
            BTreeSet::new()
        }
    }

    // formal: core — Supply the original sibling and baseline evidence only on the supported namespace. | install_replay_plan::setup_namespace_inputs
    async fn verify_siblings(
        siblings: impl Future<Output = Vec<(i32, u64)>>,
        preexisting: &BTreeSet<(i32, u64)>,
    ) -> Result<()> {
        #[cfg(target_os = "linux")]
        {
            let (siblings, preexisting) = setup_namespace_inputs(true, siblings, preexisting)
                .ok_or_else(command_join_error)?;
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
            setup_namespace_inputs(false, siblings, preexisting)
                .map(|_| ())
                .ok_or_else(command_join_error)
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

#[cfg(test)]
#[test]
fn installation_digest_preserves_the_original_v2_byte_frame() {
    let plan = CommandPlan {
        commands: vec!["echo café".into(), "printf \"ready\"".into()],
        timeout_seconds: 5,
        total_timeout_seconds: 13,
        output_limit_bytes: 2048,
    };
    let intent = InstallIntent::from_plan("installation-v2", plan.clone());
    assert_eq!(intent.request_sha256, "a9454a5b757d48e0dfb908f38bb89279478bda5a1cf41cf30138478136a59eef");
    assert_eq!(
        InstallIntent::from_plan("a-different-operation", plan).request_sha256,
        intent.request_sha256,
    );
}

//! Kernel-neutral sandbox supervisor for the fenced runtime protocol.

mod agent_attachment;
mod agent_filesystem;
mod agent_home;
mod agent_home_template;
mod agent_skill_install;
mod agent_skill_upgrade;
mod bridge;
mod browser;
mod checkpoint_archive;
mod checkpoint_manifest;
mod command;
mod config;
mod control_auth;
mod conversation;
mod desktop_ownership;
mod desktop_process;
mod failure;
mod fs_durability;
mod git;
mod github_proxy;
mod history;
mod home_initializer;
mod home_restore_inspection;
mod install;
mod install_state;
mod install_state_validation;
mod lanes;
mod ledger_format;
mod ledger_import;
mod ledger_reclamation;
mod ledger_storage;
mod link;
mod manager_ownership;
mod mutation_authority;
#[cfg(test)]
#[allow(dead_code)]
#[path = "mutation_authority_v1_tests.rs"]
mod mutation_authority_v1;
mod mutation_capacity;
mod mutation_journal;
mod mutation_ledger;
mod mutation_recovery;
mod mutation_scope;
mod mutation_store;
mod paths;
mod persistent_home;
mod pool_bootstrap;
mod publication_qualification;
mod repository_snapshot;
mod resource_cgroup;
mod resource_network;
mod resources;
mod retirement_archive;
mod retirement_format;
mod skills;
mod snapshot_export;
mod supervisor;
mod tool_proxy;
mod upstream;
mod upstream_compaction;
mod upstream_guard;
mod upstream_target;
mod wire_operation;
mod workspace_journal;
mod workspace_removal_intent;
mod workspace_removal_paths;
mod workspace_removal_writer;
mod workspace_runtime;
mod workspace_source;
mod worktree;
#[cfg(any(target_os = "linux", test))]
mod writer_control_relay;
mod writer_fence;
mod writer_process;

const SANDBOX_INITIALIZER_PATH: &str = "/usr/local/libexec/cma/initialize-sandbox";

fn init_tracing() {
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .try_init();
}

fn exit_with_error(error: impl std::fmt::Display) -> ! {
    init_tracing();
    tracing::error!(%error, "runtime supervisor stopped");
    std::process::exit(2);
}

fn try_run_sync_command(arguments: &[std::ffi::OsString]) -> Option<Result<(), String>> {
    if arguments.len() == 1 && arguments[0] == "--print-build-info" {
        let Some(version) = option_env!("CHRONO_BUILD") else {
            return Some(Err("Runtime build version is missing".into()));
        };
        let Some(source_sha) = option_env!("CHRONO_BUILD_SHA") else {
            return Some(Err("Runtime source SHA is missing".into()));
        };
        println!(
            "{}",
            serde_json::json!({"version": version, "source_sha": source_sha})
        );
        return Some(Ok(()));
    }
    if arguments
        .first()
        .is_some_and(|arg| arg == "--inspect-restored-home")
    {
        return Some(home_restore_inspection::run(&arguments[1..]));
    }
    if arguments
        .first()
        .is_some_and(|arg| arg == "--cutover-ledger-v1")
    {
        return Some(
            ledger_import::cutover_command().map_err(|error| format!("{}: {error}", error.code)),
        );
    }
    if arguments.len() == 2
        && (arguments[0] == "--initialize-home" || arguments[0] == "--initialize-home-tree")
    {
        let initialize = if arguments[0] == "--initialize-home-tree" {
            home_initializer::initialize_home_tree
        } else {
            home_initializer::initialize
        };
        return Some(
            initialize(
                std::path::Path::new(&arguments[1]),
                std::path::Path::new("/usr/share/cma-runtime-home"),
            )
            .map_err(|error| format!("initialize persistent home: {error}")),
        );
    }
    None
}

fn main() {
    let arguments: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if let Some(result) = try_run_sync_command(&arguments) {
        result.unwrap_or_else(|error| exit_with_error(error));
        return;
    }
    if arguments.len() == 1 && arguments[0] == "--assign-runtime" {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap_or_else(|error| exit_with_error(error))
            .block_on(pool_bootstrap::assign_from_stdio())
            .unwrap_or_else(|error| exit_with_error(error));
        return;
    }
    // Initialize machine-id and bind the bootstrap socket before Tokio/tracing
    // so kubelet's first readiness probe succeeds immediately.
    let waiting = publication_qualification::requested(&arguments)
        || (arguments.len() == 1 && arguments[0] == "--wait-for-assignment");
    let (preinit_done, prebound) = if waiting {
        prebind_for_assignment().unwrap_or_else(|error| exit_with_error(error))
    } else {
        (false, None)
    };
    init_tracing();
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap_or_else(|error| exit_with_error(error))
        .block_on(run_arguments_with_prebound(
            arguments,
            preinit_done,
            prebound,
        ))
        .unwrap_or_else(|error| exit_with_error(error));
}

type PreboundAssignment = (bool, Option<pool_bootstrap::BoundAssignmentSocket>);

fn prebind_for_assignment() -> Result<PreboundAssignment, String> {
    require_serving_contract(layer3_adapter::RUNTIME_CONTRACT_VERSION)
        .map_err(|error| error.diagnostic())?;
    let initializer = std::path::Path::new(SANDBOX_INITIALIZER_PATH);
    let mut preinit_done = false;
    if initializer
        .try_exists()
        .map_err(|_| "inspect runtime image initializer")?
    {
        if !home_initializer::try_initialize_builtin_machine_id(initializer)? {
            return Ok((false, None));
        }
        preinit_done = true;
    }
    let bound = pool_bootstrap::bind_assignment_socket()?;
    Ok((preinit_done, Some(bound)))
}

#[cfg(test)]
thread_local! { static TRAP_SERVING_STARTUP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

#[cfg(test)]
async fn run_arguments(arguments: Vec<std::ffi::OsString>) -> Result<(), String> {
    run_arguments_with_prebound(arguments, false, None).await
}

async fn run_arguments_with_prebound(
    arguments: Vec<std::ffi::OsString>,
    preinit_done: bool,
    prebound: Option<pool_bootstrap::BoundAssignmentSocket>,
) -> Result<(), String> {
    if let Some(result) = try_run_sync_command(&arguments) {
        return result;
    }
    #[cfg(target_os = "linux")]
    if arguments.len() == 1 && arguments[0] == desktop_process::guardian::COMMAND {
        return desktop_process::guardian::run().await;
    }
    if arguments
        .first()
        .is_some_and(|arg| arg == "--export-ledger-v1-evidence")
    {
        if arguments.len() != 2 {
            return Err("ledger_evidence_arguments_invalid".into());
        }
        return ledger_import::evidence::command(arguments[1].clone().into()).await;
    }
    if arguments.len() == 1 && arguments[0] == "--inspect-ledger-v1" {
        return ledger_import::inspect_command().await;
    }
    if arguments.len() == 1 && arguments[0] == "--validate-ledger-v1" {
        return ledger_import::validate_command().await;
    }
    if arguments.len() == 3 && arguments[0] == "--preview-ledger-retirement" {
        let digest = arguments[2]
            .to_str()
            .ok_or("invalid ledger snapshot digest")?;
        return ledger_import::retirement_preview_command(
            arguments[1].clone().into(),
            digest.into(),
        )
        .await;
    }
    if arguments.len() == 2 && arguments[0] == "--plan-ledger-v1" {
        return ledger_import::plan_command(std::path::PathBuf::from(&arguments[1])).await;
    }
    if arguments.len() == 6 && arguments[0] == "--stage-ledger-retirement" {
        let plan_digest = arguments[2].to_str().ok_or("invalid ledger plan digest")?;
        let observation_digest = arguments[4]
            .to_str()
            .ok_or("invalid ledger snapshot digest")?;
        return ledger_import::retirement_stage_command(
            arguments[1].clone().into(),
            plan_digest.into(),
            arguments[3].clone().into(),
            observation_digest.into(),
            arguments[5].clone().into(),
        )
        .await;
    }
    if arguments.len() == 3 && arguments[0] == "--verify-ledger-plan" {
        let digest = arguments[2].to_str().ok_or("invalid ledger plan digest")?;
        return ledger_import::verify_plan_command(arguments[1].clone().into(), digest.into())
            .await;
    }
    if arguments.len() == 3 && arguments[0] == "--verify-ledger-retirement" {
        let digest = arguments[2]
            .to_str()
            .ok_or("invalid ledger retirement digest")?;
        return ledger_import::retirement_verify_command(
            arguments[1].clone().into(),
            digest.into(),
        )
        .await;
    }
    if arguments.len() == 4 && arguments[0] == "--stage-ledger-v1" {
        let digest = arguments[2].to_str().ok_or("invalid ledger plan digest")?;
        return ledger_import::stage_command(
            arguments[1].clone().into(),
            digest.into(),
            arguments[3].clone().into(),
        )
        .await;
    }
    if arguments.len() == 2 && arguments[0] == "--verify-ledger-storage" {
        return ledger_storage::probe(std::path::Path::new(&arguments[1]))
            .await
            .map_err(|error| error.to_string());
    }
    if arguments.len() == 1 && arguments[0] == "--assign-runtime" {
        return pool_bootstrap::assign_from_stdio().await;
    }
    let qualification = publication_qualification::requested(&arguments);
    let waiting =
        qualification || (arguments.len() == 1 && arguments[0] == "--wait-for-assignment");
    if let Some(command) = arguments.first() {
        if command == "--export-home-snapshot" {
            return snapshot_export::run(&arguments[1..])
                .await
                .map_err(|error| error.to_string());
        }
        if !waiting {
            return Err("unknown runtime command".into());
        }
    }
    #[cfg(test)]
    if TRAP_SERVING_STARTUP.get() {
        return Err("serving_startup_trapped".into());
    }
    require_serving_contract(layer3_adapter::RUNTIME_CONTRACT_VERSION)
        .map_err(|error| error.diagnostic())?;
    // Register PID 1 SIGTERM/SIGINT disposition once before any startup I/O so
    // retirement during initialization, assignment handoff, or Supervisor::start
    // never drops SIGTERM and stalls for kubelet's 30s terminationGracePeriodSeconds.
    let mut shutdown = ShutdownSignal::install();
    let standalone = if waiting {
        None
    } else {
        let auth = control_auth::ControlAuth::from_environment()?;
        Some((config::RuntimeConfig::from_environment()?, auth))
    };
    // Native pools invoke this binary directly. Initialize image-specific
    // identity or trust before advertising readiness, never while seeding a reusable home.
    if preinit_done {
        tracing::info!("runtime image initialization completed");
    } else {
        let initializer = std::path::Path::new(SANDBOX_INITIALIZER_PATH);
        if initializer
            .try_exists()
            .map_err(|_| "inspect runtime image initializer")?
        {
            if !home_initializer::try_initialize_builtin_machine_id(initializer)? {
                let mut child = tokio::process::Command::new(initializer)
                    .env_clear()
                    .kill_on_drop(true)
                    .spawn()
                    .map_err(|_| "start runtime image initializer")?;
                let status = tokio::select! {
                    status = child.wait() => Some(status.map_err(|_| "wait for runtime image initializer")?),
                    () = shutdown.wait() => None,
                };
                let Some(status) = status else {
                    let _ = child.kill().await;
                    return Ok(());
                };
                if !status.success() {
                    return Err("runtime image initialization failed".into());
                }
            }
            tracing::info!("runtime image initialization completed");
        }
    }
    if qualification {
        publication_qualification::arm();
    }
    let (mut config, control_auth, _assignment_server) = if let Some((config, auth)) = standalone {
        (config, auth, None)
    } else {
        let (assigned, server) =
            pool_bootstrap::wait_for_assignment(&mut shutdown, prebound).await?;
        if let Some((fault, confirmed)) = assigned.startup_failure {
            tokio::select! {
                result = pool_bootstrap::apply_staging_startup_failure(&server, fault, confirmed) => {
                    result?;
                }
                () = shutdown.wait() => return Ok(()),
            }
        }
        (assigned.config, Some(assigned.auth), Some(server))
    };
    if shutdown.is_triggered() {
        return Ok(());
    }
    config.configure_stale_turn_seal(control_auth.is_some());
    let bind = config.bind;
    let startup_started = std::time::Instant::now();
    let writer_boundary = writer_fence::SupervisorBoundary::install()?;
    let supervisor = tokio::select! {
        result = supervisor::Supervisor::start(config, writer_boundary) => {
            result.map_err(|error| error.diagnostic())?
        }
        () = shutdown.wait() => return Ok(()),
    };
    if qualification {
        return Err(
            "publication qualification did not reach the initial publication boundary".into(),
        );
    }
    if shutdown.is_triggered() {
        supervisor.shutdown_desktop().await;
        return Ok(());
    }
    let listener = tokio::net::TcpListener::bind(bind)
        .await
        .map_err(|error| format!("bind runtime supervisor at {bind}: {error}"))?;
    supervisor.observe_listener_ready(startup_started);
    tracing::info!(
        %bind,
        runtime_contract = layer3_adapter::RUNTIME_CONTRACT_VERSION,
        stale_turn_seal_enabled = supervisor.stale_turn_seal_enabled(),
        "runtime supervisor listening"
    );
    let router = runtime_router(supervisor.clone(), control_auth);
    // Runtime WebSockets carry interactive desktop and conversation frames.
    // Flush small frames immediately instead of waiting for TCP coalescing.
    use axum::serve::ListenerExt as _;
    let listener = listener.tap_io(|stream| {
        if let Err(error) = stream.set_nodelay(true) {
            tracing::warn!(%error, "could not disable runtime TCP coalescing");
        }
    });
    axum::serve(listener, router)
        .with_graceful_shutdown(async move {
            shutdown.wait().await;
            supervisor.shutdown_desktop().await;
        })
        .await
        .map_err(|error| format!("serve runtime supervisor: {error}"))
}

fn runtime_router(
    supervisor: std::sync::Arc<supervisor::Supervisor>,
    auth: Option<std::sync::Arc<control_auth::ControlAuth>>,
) -> axum::Router {
    let router = link::router(supervisor);
    match auth {
        Some(auth) => router.layer(axum::middleware::from_fn_with_state(
            auth,
            control_auth::authenticate,
        )),
        None => router,
    }
}

fn require_serving_contract(version: &str) -> failure::Result<()> {
    if version == "4" {
        Ok(())
    } else {
        Err(failure::RuntimeError::rejected(
            "runtime_contract_unsupported",
            "runtime serving requires contract 4",
        ))
    }
}

pub(crate) struct ShutdownSignal {
    triggered: tokio::sync::watch::Receiver<bool>,
}

impl ShutdownSignal {
    fn install() -> Self {
        let (tx, rx) = tokio::sync::watch::channel(false);
        #[cfg(unix)]
        let mut terminate =
            match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
                Ok(signal) => Some(signal),
                Err(error) => {
                    tracing::warn!(%error, "could not install termination signal handler");
                    None
                }
            };
        tokio::spawn(async move {
            let interrupt = async {
                if let Err(error) = tokio::signal::ctrl_c().await {
                    tracing::warn!(%error, "could not install interrupt signal handler");
                    std::future::pending::<()>().await;
                }
            };
            #[cfg(unix)]
            let terminate = async move {
                match terminate.as_mut() {
                    Some(signal) => {
                        signal.recv().await;
                    }
                    None => std::future::pending::<()>().await,
                }
            };
            #[cfg(not(unix))]
            let terminate = std::future::pending::<()>();
            tokio::select! {
                () = interrupt => {}
                () = terminate => {}
            }
            let _ = tx.send(true);
        });
        Self { triggered: rx }
    }

    pub(crate) fn is_triggered(&self) -> bool {
        *self.triggered.borrow()
    }

    pub(crate) async fn wait(&mut self) {
        if *self.triggered.borrow() {
            return;
        }
        let _ = self.triggered.wait_for(|triggered| *triggered).await;
    }
}

//! Format selection precedes installation recovery, desktop launch and serving.
use std::{future::Future, time::Duration};

use super::*;

const DEFAULT_DESKTOP_STARTUP_BUDGET: Duration = Duration::from_secs(30);
const EXTENDED_DESKTOP_STARTUP_BUDGET: Duration = Duration::from_secs(90);
const DESKTOP_OBSERVATION_INTERVAL: Duration = Duration::from_millis(100);
#[cfg(test)]
use crate::desktop_process::legacy::DESKTOP_PROBE_INTERVAL;

struct Prepared {
    boot_id: String,
    home: Option<crate::persistent_home::Binding>,
    _writer: Option<std::fs::File>,
    selection: Option<crate::ledger_format::Selection>,
}

fn prepare(config: &RuntimeConfig, indexed: bool) -> Result<Prepared> {
    if config.home_identity.is_none() {
        crate::fs_durability::create_dir_all(&config.home).map_err(|error| {
            RuntimeError::unavailable("home_unavailable", format!("create sandbox home: {error}"))
        })?;
    }
    if !path_is_directory(&config.home) {
        return Err(RuntimeError::rejected(
            "home_invalid",
            "sandbox home is not a directory",
        ));
    }
    // Boot identifies the actual supervisor process. Lifecycle operations
    // retain their admitted key across attempts independently of this value.
    let boot_id = uuid::Uuid::new_v4().simple().to_string();
    let _removal_writer = crate::workspace_removal_writer::claim(config, &boot_id)?;
    let selection = if indexed {
        Some(crate::ledger_format::select(config)?)
    } else {
        None
    };
    let home = crate::persistent_home::initialize(config)?;
    crate::workspace_removal_writer::publish_claim(config, &boot_id)?;
    Ok(Prepared {
        boot_id,
        home,
        _writer: _removal_writer,
        selection,
    })
}

impl Supervisor {
    #[cfg(test)]
    pub(crate) async fn start_http_fixture(config: RuntimeConfig) -> Result<Arc<Self>> {
        // HTTP contract tests drive recovery through requests. Their fixture
        // owns the boot and closes its ledger before starting the replacement.
        let supervisor = Self::prepare_supervisor(config, SupervisorBoundary::default()).await?;
        Self::finish_startup(supervisor).await
    }

    #[cfg(test)]
    pub(crate) async fn close_http_fixture(self) {
        self.mutations.close_fixture_ledger().await;
    }

    pub(crate) async fn start(
        config: RuntimeConfig,
        writer_boundary: SupervisorBoundary,
    ) -> Result<Arc<Self>> {
        let supervisor = Self::prepare_supervisor(config, writer_boundary).await?;
        let desktop_started = tokio::time::Instant::now();
        let supervisor = Self::finish_startup(supervisor).await?;
        if supervisor.desktop_process.is_some() {
            supervisor.observe_desktop_ready(desktop_started);
        }
        supervisor.start_workspace_sweeper();
        Ok(supervisor)
    }

    pub(super) async fn prepare_supervisor(
        config: RuntimeConfig,
        writer_boundary: SupervisorBoundary,
    ) -> Result<Arc<Self>> {
        // The archive is a required admission dependency once activated. Open
        // it before even home-generation publication or installation recovery.
        let retirement = crate::retirement_format::select(&config)?
            .open(&config)
            .await?;
        let mut prepared = prepare(&config, true)?;
        let ledger = prepared
            .selection
            .take()
            .expect("production format selection")
            .open(&config)
            .await?;
        Self::from_prepared(config, writer_boundary, prepared, ledger, retirement)
    }

    pub(super) async fn finish_startup(supervisor: Arc<Self>) -> Result<Arc<Self>> {
        Self::finish_startup_with_probe(supervisor, || async {
            tokio::net::TcpStream::connect("127.0.0.1:6080")
                .await
                .is_ok()
        })
        .await
    }

    pub(crate) fn observe_listener_ready(&self, since: std::time::Instant) {
        tracing::info!(
            event = "bootstrap_phase",
            phase = "listener_ready",
            boot = self.boot_id(),
            elapsed_ms = since.elapsed().as_millis() as u64,
            "runtime control listener bound"
        );
    }

    fn desktop_startup_budget(&self) -> Duration {
        if self.config.extended_desktop_startup {
            EXTENDED_DESKTOP_STARTUP_BUDGET
        } else {
            DEFAULT_DESKTOP_STARTUP_BUDGET
        }
    }

    fn observe_desktop_ready(self: &Arc<Self>, since: tokio::time::Instant) {
        use crate::desktop_process::DesktopState;

        let handle = Arc::downgrade(self);
        let boot = self.boot_id().to_owned();
        let deadline = tokio::time::Instant::now()
            + self.desktop_startup_budget()
            + DESKTOP_OBSERVATION_INTERVAL;
        // Evidence follows the desktop state without holding a supervisor
        // reference across waits or gating the caller that binds the listener.
        tokio::spawn(async move {
            loop {
                match handle.upgrade().and_then(|runtime| runtime.desktop_state()) {
                    Some(DesktopState::Ready) => {
                        tracing::info!(
                            event = "bootstrap_phase",
                            phase = "desktop_ready",
                            boot,
                            elapsed_ms = since.elapsed().as_millis() as u64,
                            "initial desktop readiness observed"
                        );
                        return;
                    }
                    Some(DesktopState::Starting | DesktopState::Restarting)
                        if tokio::time::Instant::now() < deadline =>
                    {
                        tokio::time::sleep(DESKTOP_OBSERVATION_INTERVAL).await;
                    }
                    _ => return,
                }
            }
        });
    }

    async fn finish_startup_with_probe<Fut>(
        supervisor: Arc<Self>,
        connect: impl FnMut() -> Fut + Send + 'static,
    ) -> Result<Arc<Self>>
    where
        Fut: Future<Output = bool> + Send + 'static,
    {
        if let Err(error) = supervisor.recover_journals().await {
            supervisor.shutdown_desktop().await;
            return Err(error);
        }
        if supervisor.config.machine_included {
            if let Some(desktop) = &supervisor.desktop_process {
                desktop
                    .start_background_with_probe(supervisor.desktop_startup_budget(), connect)
                    .await;
            }
        }
        Ok(supervisor)
    }

    #[cfg(test)]
    pub(super) async fn start_with_stalled_desktop(config: RuntimeConfig) -> Result<Arc<Self>> {
        let mut supervisor =
            Self::prepare_supervisor(config, SupervisorBoundary::default()).await?;
        let inner = Arc::get_mut(&mut supervisor).expect("unpublished supervisor fixture");
        inner.config.machine_included = true;
        inner.desktop_process = Some(crate::desktop_process::DesktopSession::Legacy(Box::new(
            crate::desktop_process::legacy::LegacyDesktop::probe_only("fixture-desktop".into()),
        )));
        Self::finish_startup_with_probe(supervisor, std::future::pending::<bool>).await
    }

    #[cfg(test)]
    pub(super) async fn wait_for_desktop_ready(&self) -> bool {
        match &self.desktop_process {
            Some(desktop) => desktop.wait_initial_ready().await,
            None => true,
        }
    }

    // Existing V1 fixtures deliberately keep their original format.
    #[cfg(test)]
    pub(crate) fn new(
        config: RuntimeConfig,
        writer_boundary: SupervisorBoundary,
    ) -> Result<Arc<Self>> {
        let prepared = prepare(&config, false)?;
        crate::retirement_format::require_absent(&config)?;
        Self::from_prepared(config, writer_boundary, prepared, None, None)
    }

    #[cfg(test)]
    pub(crate) fn with_ready_desktop_for_test(mut self: Arc<Self>, token: String) -> Arc<Self> {
        let inner = Arc::get_mut(&mut self).expect("unique supervisor fixture");
        inner.config.machine_included = true;
        inner.desktop_process = Some(crate::desktop_process::DesktopSession::Legacy(Box::new(
            crate::desktop_process::legacy::LegacyDesktop::ready_for_test(token),
        )));
        self
    }

    fn from_prepared(
        config: RuntimeConfig,
        writer_boundary: SupervisorBoundary,
        prepared: Prepared,
        ledger: Option<Arc<crate::mutation_ledger::Ledger>>,
        retirement: Option<crate::retirement_format::Reader>,
    ) -> Result<Arc<Self>> {
        let Prepared {
            boot_id,
            home,
            _writer,
            ..
        } = prepared;
        match &retirement {
            Some(reader) => reader.verify()?,
            None => crate::retirement_format::require_absent(&config)?,
        }
        let phase = super::recovery::recover_installation_phase(&config, home.as_ref())?;
        let desktop_process = if config.machine_included {
            Some(crate::desktop_process::DesktopSession::start(&config)?)
        } else {
            None
        };
        Ok(Arc::new(Self {
            desktop_ownership: crate::desktop_ownership::DesktopReceiver::new(
                config.state_root.join("desktop-owner"),
                crate::desktop_ownership::Identity {
                    sandbox: config.sandbox_id.clone(),
                    generation: config.generation,
                    home: config.home_identity.clone(),
                    boot: boot_id.clone(),
                },
            ),
            manager_ownership: crate::manager_ownership::ManagerOwnership::new(
                config.state_root.join("agent-manager-owners"),
            ),
            mutations: crate::mutation_store::Store::new(config.clone(), ledger)
                .with_retirement(retirement),
            config,
            boot_id,
            phase: RwLock::new(phase),
            allow_unowned_preparation: phase == Phase::Provisioned,
            operation_gate: Arc::new(RwLock::new(())),
            slot_gates: std::sync::Mutex::new(HashMap::new()),
            worktree_gate: Arc::new(Mutex::new(())),
            spawn_slot_gate: Arc::new(Mutex::new(())),
            credential: CredentialHolder::new(),
            agents: RwLock::new(BTreeMap::new()),
            dormant_slots: RwLock::new(BTreeMap::new()),
            browsers: Mutex::new(BTreeMap::new()),
            resources: crate::resources::Sampler::new(
                crate::resources::Roots::default(),
                std::time::Instant::now(),
            ),
            writer_boundary,
            http: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(std::time::Duration::from_secs(120))
                .build()
                .expect("skill HTTP client builds"),
            desktop_process,
        }))
    }
}

#[cfg(test)]
#[path = "supervisor_startup_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "home_restore_preflight_tests.rs"]
mod home_restore_preflight_tests;

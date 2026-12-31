//! Lifetime ownership of the runtime's shared desktop process group.
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

#[cfg(not(target_os = "linux"))]
use cma_runtime::desktop_legacy_plan::desktop_guardian_unavailable;
#[cfg(target_os = "linux")]
use cma_runtime::desktop_legacy_plan::DESKTOP_LAUNCHER;
use cma_runtime::desktop_legacy_plan::{
    desktop_invalidation_binding, desktop_legacy_command, desktop_observed_invalidation,
    desktop_spawn_permit, desktop_spawn_token,
};

#[cfg(target_os = "linux")]
use cma_runtime::desktop_lifecycle::{
    desktop_cleanup_events, desktop_guardian_success, desktop_signal_error,
};
#[cfg(unix)]
use cma_runtime::desktop_lifecycle::{desktop_drop_target, DesktopDropStep};
#[cfg(unix)]
use cma_runtime::desktop_process_identity::desktop_exit_observed;
use cma_runtime::desktop_process_identity::{
    desktop_generation_active, desktop_start_mode, desktop_supervision_flag,
};
#[cfg(target_os = "linux")]
use cma_runtime::desktop_process_identity::{
    desktop_group_target, desktop_guardian_event, desktop_managed_pid, desktop_process_stamp,
};
use cma_runtime::desktop_process_state::{
    desktop_invalidation, desktop_mode, desktop_pre_exec, desktop_spawn_claim,
    desktop_spawn_transition, desktop_start_error, DesktopInvalidation, DesktopSpawnTransition,
};
pub(crate) use cma_runtime::desktop_process_state::{DesktopState, DesktopUnavailable};
use tokio::process::{Child, Command};
use tokio::sync::watch;

use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::writer_fence::{ManagedChild, ManagedSpawnPermit};

#[cfg(target_os = "linux")]
const LAUNCHER: &str = DESKTOP_LAUNCHER;

#[cfg(target_os = "linux")]
pub(crate) mod guardian;
pub(crate) mod legacy;
#[cfg(any(target_os = "linux", test))]
mod restart_budget;
#[cfg(target_os = "linux")]
pub(crate) mod supervision;
pub(crate) mod transport;

#[cfg(target_os = "linux")]
use guardian::GenerationDirectory;

// formal: core — Look up the setting, apply the checked literal flag, and render its refusal. | desktop_process_identity::desktop_supervision_flag
pub(crate) fn supervision_enabled(
    env: &std::collections::BTreeMap<String, String>,
) -> std::result::Result<bool, String> {
    const FLAG: &str = "CHRONO_RUNTIME_DESKTOP_SUPERVISION_ENABLED";
    desktop_supervision_flag(env.get(FLAG).map(String::as_str))
        .map_err(|_| format!("{FLAG} must be true or false"))
}

#[derive(Clone)]
pub(crate) struct DesktopGeneration {
    token: String,
    invalidation: Option<watch::Receiver<()>>,
    #[cfg(target_os = "linux")]
    listener: Option<std::sync::Arc<transport::DisplayBinding>>,
}

impl DesktopGeneration {
    pub(crate) fn legacy(token: String) -> Self {
        Self {
            token,
            invalidation: None,
            #[cfg(target_os = "linux")]
            listener: None,
        }
    }

    #[cfg(target_os = "linux")]
    fn supervised(token: String, listener: transport::DisplayBinding) -> (Self, watch::Sender<()>) {
        let mut generation = Self::legacy(token);
        generation.listener = Some(std::sync::Arc::new(listener));
        generation.with_invalidation()
    }

    // formal: core — Retain the new invalidation receiver and return its original owner. | desktop_legacy_plan::desktop_invalidation_binding
    pub(crate) fn with_invalidation(mut self) -> (Self, watch::Sender<()>) {
        let (owner, invalidation) = watch::channel(());
        let (owner, receiver) = desktop_invalidation_binding(owner, invalidation);
        self.invalidation = receiver;
        (self, owner)
    }

    pub(crate) fn token(&self) -> &str {
        &self.token
    }

    pub(crate) fn active(&self) -> bool {
        desktop_generation_active(self.invalidation_status())
    }

    // formal: core — Project the original native invalidation observation. | desktop_legacy_plan::desktop_observed_invalidation
    fn invalidation_status(&self) -> Option<std::result::Result<bool, ()>> {
        desktop_observed_invalidation(self.invalidation.as_ref().map(watch::Receiver::has_changed))
    }

    // formal: core — Observe and follow the generation's invalidation watch. | desktop_process_state::desktop_invalidation
    pub(crate) async fn invalidated(&self) {
        match desktop_invalidation(self.invalidation.clone()) {
            DesktopInvalidation::Watch(mut signal) => {
                // The generation owner is dropped before replacement can begin.
                let _ = signal.changed().await;
            }
            DesktopInvalidation::Pending => std::future::pending::<()>().await,
        }
    }
}

pub(crate) enum DesktopSession {
    Legacy(Box<legacy::LegacyDesktop>),
    #[cfg(target_os = "linux")]
    Supervised(Box<supervision::Supervision>),
}

impl DesktopSession {
    // formal: core — Select the supervised desktop on supported hosts when enabled. | desktop_process_state::desktop_mode
    pub(crate) fn start(config: &RuntimeConfig) -> Result<Self> {
        let supervised = desktop_mode(
            cfg!(target_os = "linux"),
            config.desktop_supervision_enabled,
        );
        if supervised {
            #[cfg(target_os = "linux")]
            return Ok(Self::Supervised(Box::new(supervision::Supervision::new(
                config.clone(),
            ))));
        }
        Ok(Self::Legacy(Box::new(legacy::LegacyDesktop::starting(
            config.clone(),
        ))))
    }

    /// The current boot's retained desktop session leader and its kernel start time.
    /// Callers must match both fields in the process snapshot used to prove ancestry.
    #[cfg(target_os = "linux")]
    pub(crate) fn live_process_identity(&self) -> Option<(i32, u64)> {
        match self {
            Self::Legacy(process) => process.live_process_identity(),
            Self::Supervised(process) => process.live_process_identity(),
        }
    }

    pub(crate) fn status(&self) -> DesktopState {
        match self {
            Self::Legacy(process) => process.status(),
            #[cfg(target_os = "linux")]
            Self::Supervised(process) => process.status(),
        }
    }

    pub(crate) fn generation(&self) -> std::result::Result<DesktopGeneration, DesktopUnavailable> {
        match self {
            Self::Legacy(process) => process.generation(),
            #[cfg(target_os = "linux")]
            Self::Supervised(process) => process.generation(),
        }
    }

    pub(crate) async fn start_background_with_probe<Fut>(
        &self,
        budget: std::time::Duration,
        connect: impl FnMut() -> Fut + Send + 'static,
    ) where
        Fut: std::future::Future<Output = bool> + Send + 'static,
    {
        match self {
            Self::Legacy(process) => process.start_background_with_probe(budget, connect).await,
            #[cfg(target_os = "linux")]
            Self::Supervised(process) => {
                let _ = connect;
                process.start_background(budget).await;
            }
        }
    }

    #[cfg(test)]
    pub(crate) async fn wait_initial_ready(&self) -> bool {
        match self {
            Self::Legacy(process) => process.wait_initial_ready().await,
            #[cfg(target_os = "linux")]
            Self::Supervised(process) => process.wait_initial_ready().await,
        }
    }

    pub(crate) async fn shutdown(&self) {
        match self {
            Self::Legacy(process) => process.shutdown().await,
            #[cfg(target_os = "linux")]
            Self::Supervised(process) => process.shutdown().await,
        }
    }
}

#[derive(Clone, Default)]
struct DesktopLaunch(Arc<AtomicU8>);

impl DesktopLaunch {
    // formal: core — Apply the selected unconditional close to the atomic gate. | desktop_process_state::desktop_spawn_transition
    fn close(&self) {
        let (_, closed) = desktop_spawn_transition(DesktopSpawnTransition::Close);
        self.0.store(closed, Ordering::Relaxed);
    }

    // formal: core — Apply the selected claim transition and retain the successful claim. | desktop_process_state::desktop_spawn_transition
    fn claim(&self) -> Option<DesktopSpawn<'_>> {
        // A claim at the end of launch preparation orders the spawn against
        // close. The owner awaits the blocking job to settle a claimed spawn.
        let (before, after) = desktop_spawn_transition(DesktopSpawnTransition::Claim);
        let observed = self.0.compare_exchange(
            before.expect("claim has a source state"),
            after,
            Ordering::Relaxed,
            Ordering::Relaxed,
        );
        desktop_spawn_claim(observed).then(|| DesktopSpawn(self))
    }

    // formal: core — Preserve the result of starting and the original error code. | desktop_process_state::desktop_start_error
    fn submit(
        self,
        start: impl FnOnce(&Self) -> std::io::Result<Option<DesktopProcess>> + Send + 'static,
    ) -> tokio::task::JoinHandle<Result<Option<DesktopProcess>>> {
        tokio::task::spawn_blocking(move || {
            desktop_start_error(start(&self)).map_err(|(code, error)| {
                RuntimeError::unavailable(code, format!("start desktop session: {error}"))
            })
        })
    }

    // formal: core — Preserve the launch result and map the exact join failure. | desktop_process_state::desktop_start_error
    async fn start(self, config: RuntimeConfig) -> Result<Option<DesktopProcess>> {
        let observed = self
            .submit(move |launch| DesktopProcess::start(&config, launch))
            .await;
        desktop_start_error(observed)
            .map_err(|(code, error)| RuntimeError::unavailable(code, error.to_string()))?
    }
}

struct DesktopSpawn<'a>(&'a DesktopLaunch);

impl Drop for DesktopSpawn<'_> {
    // formal: core — Release the claim only when the gate still holds it. | desktop_process_state::desktop_spawn_transition
    fn drop(&mut self) {
        let (before, after) = desktop_spawn_transition(DesktopSpawnTransition::Release);
        let _ = self.0 .0.compare_exchange(
            before.expect("release has a source state"),
            after,
            Ordering::Relaxed,
            Ordering::Relaxed,
        );
    }
}

pub(crate) struct DesktopProcess {
    child: Child,
    _managed: ManagedChild,
    token: String,
    #[cfg(target_os = "linux")]
    identity: Option<(i32, u64)>,
    #[cfg(target_os = "linux")]
    guard_files: Option<GenerationDirectory>,
    #[cfg(target_os = "linux")]
    backend: Option<std::sync::Arc<transport::OwnedListener>>,
}

impl DesktopProcess {
    fn start(config: &RuntimeConfig, launch: &DesktopLaunch) -> std::io::Result<Option<Self>> {
        let (_, closed) = desktop_spawn_transition(DesktopSpawnTransition::Close);
        match desktop_start_mode(
            launch.0.load(Ordering::Relaxed),
            closed,
            config.desktop_supervision_enabled,
        ) {
            None => Ok(None),
            Some(true) => Self::start_guarded(config, launch),
            Some(false) => Self::start_legacy(config, launch),
        }
    }

    // formal: core — Prepare the exact legacy launcher and remove its guarded-only environment. | desktop_legacy_plan::desktop_legacy_command
    fn start_legacy(
        config: &RuntimeConfig,
        launch: &DesktopLaunch,
    ) -> std::io::Result<Option<Self>> {
        let options = desktop_legacy_command();
        let mut command = Command::new(options.executable);
        command
            .env_clear()
            .envs(&config.install_env)
            .current_dir(&config.home);
        for key in options.remove {
            command.env_remove(key);
        }
        Self::spawn_with_gate(command, options.kill_on_drop, launch)
    }

    #[cfg(test)]
    fn spawn(command: Command) -> std::io::Result<Self> {
        Self::spawn_in_group(command, true)
    }

    #[cfg(test)]
    fn spawn_in_group(command: Command, kill_on_drop: bool) -> std::io::Result<Self> {
        Self::spawn_with_gate(command, kill_on_drop, &DesktopLaunch::default())
            .map(|child| child.expect("test launch gate is open"))
    }

    // formal: core — Spawn only with the retained launch claim and its selected drop behavior. | desktop_legacy_plan::desktop_spawn_permit
    fn spawn_with_gate(
        mut command: Command,
        kill_on_drop: bool,
        launch: &DesktopLaunch,
    ) -> std::io::Result<Option<Self>> {
        let token = uuid::Uuid::new_v4().simple().to_string();
        let (name, value) = desktop_spawn_token(&token);
        command.env(name, value);
        // A group belongs only to this desktop. Killing just the launcher
        // bypasses its shell trap and leaves its browser/display children alive.
        #[cfg(unix)]
        unsafe {
            command.pre_exec(|| {
                if !desktop_pre_exec(libc::setsid()) {
                    return Err(std::io::Error::last_os_error());
                }
                // Browser helpers may double-fork or start their own session.
                // Keep them under the desktop launcher, rather than adopting
                // them into the runtime beside unrelated Agent processes.
                #[cfg(target_os = "linux")]
                if !desktop_pre_exec(libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0)) {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let permit = ManagedSpawnPermit::begin();
        let Some((_spawn, kill_on_drop)) = desktop_spawn_permit(launch.claim(), kill_on_drop)
        else {
            return Ok(None);
        };
        let child = command.kill_on_drop(kill_on_drop).spawn()?;
        let managed = permit.register(child.id());
        #[cfg(target_os = "linux")]
        let identity = child
            .id()
            .and_then(desktop_managed_pid)
            .and_then(|pid| guardian::leader_start_ticks(pid).map(|ticks| (pid, ticks)));
        Ok(Some(Self {
            child,
            _managed: managed,
            token,
            #[cfg(target_os = "linux")]
            identity,
            #[cfg(target_os = "linux")]
            guard_files: None,
            #[cfg(target_os = "linux")]
            backend: None,
        }))
    }

    #[cfg(not(target_os = "linux"))]
    // formal: core — Return the stable unsupported guardian refusal on non-Linux hosts. | desktop_legacy_plan::desktop_guardian_unavailable
    fn start_guarded(
        _config: &RuntimeConfig,
        _launch: &DesktopLaunch,
    ) -> std::io::Result<Option<Self>> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            desktop_guardian_unavailable(),
        ))
    }

    #[cfg(target_os = "linux")]
    // formal: core — Read the guardian pipe and apply the checked byte and read amount. | desktop_process_identity::desktop_guardian_event
    async fn guardian_event(&mut self, expected: u8) -> std::result::Result<(), String> {
        use tokio::io::AsyncReadExt as _;

        let pipe = self
            .child
            .stdout
            .as_mut()
            .ok_or("desktop guardian has no status pipe")?;
        let mut event = [0];
        let count = pipe
            .read(&mut event)
            .await
            .map_err(|error| format!("read desktop guardian status: {error}"))?;
        if !desktop_guardian_event(count, event[0], expected) {
            return Err("desktop guardian did not confirm its lifecycle event".into());
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    async fn stopped(&mut self) -> std::result::Result<(), String> {
        self.guardian_event(guardian::STOPPED).await
    }

    #[cfg(target_os = "linux")]
    // formal: core — Close the guardian input and apply the checked group target and signal outcome. | desktop_lifecycle::desktop_signal_error
    fn fence(&mut self) {
        self.child.stdin.take();
        if let Some(group) = self
            .child
            .id()
            .and_then(desktop_managed_pid)
            .and_then(desktop_group_target)
        {
            // The unreaped managed leader still anchors this group even when
            // the guardian could not account for helpers in other sessions.
            // kill(2) reports ESRCH when the target process group no longer exists.
            let status = unsafe { libc::kill(group, libc::SIGKILL) };
            let error = std::io::Error::last_os_error();
            if desktop_signal_error(status, error.raw_os_error(), libc::ESRCH) {
                tracing::warn!(%error, "could not stop fenced desktop group");
            }
        }
    }

    #[cfg(target_os = "linux")]
    // formal: core — Apply the checked ordered status events and guardian exit result. | desktop_lifecycle::desktop_cleanup_events
    async fn finish(&mut self, observed_stop: bool) -> std::result::Result<(), String> {
        self.child.stdin.take();
        tokio::time::timeout(
            guardian::CLEANUP_LIMIT + std::time::Duration::from_secs(1),
            async {
                let (stop, reaped) =
                    desktop_cleanup_events(observed_stop, guardian::STOPPED, guardian::REAPED);
                if let Some(stop) = stop {
                    self.guardian_event(stop).await?;
                }
                self.guardian_event(reaped).await?;
                let outcome = self
                    .child
                    .wait()
                    .await
                    .map_err(|error| format!("reap desktop guardian: {error}"))?;
                if !desktop_guardian_success(outcome.code()) {
                    return Err(format!("desktop guardian exited with {outcome}"));
                }
                Ok(())
            },
        )
        .await
        .map_err(|_| "desktop guardian cleanup exceeded its deadline".to_string())?
    }

    pub(crate) fn websocket_token(&self) -> &str {
        &self.token
    }

    #[cfg(target_os = "linux")]
    // formal: core — Observe the retained leader start time and apply the checked stamp. | desktop_process_identity::desktop_process_stamp
    fn live_process_identity(&self) -> Option<(i32, u64)> {
        self.identity
            .and_then(|held| desktop_process_stamp(held, guardian::leader_start_ticks(held.0)))
    }

    // formal: core — Observe the native child wait status and apply the checked exit result. | desktop_process_identity::desktop_exit_observed
    pub(crate) fn has_exited_unreaped(&self) -> bool {
        #[cfg(unix)]
        {
            let Some(pid) = self.child.id() else {
                return true;
            };
            // Inspect exit status with WNOWAIT so the process remains unreaped
            // and its process-group ID cannot be reused before Drop signals it.
            let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
            let result = unsafe {
                libc::waitid(
                    libc::P_PID,
                    pid as libc::id_t,
                    &mut info,
                    libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                )
            };
            let errno = if result != 0 {
                std::io::Error::last_os_error().raw_os_error()
            } else {
                None
            };
            // waitid(2) uses ECHILD when there is no matching child.
            desktop_exit_observed(result, info.si_signo, errno, libc::ECHILD)
        }
        #[cfg(not(unix))]
        {
            self.child.id().is_none()
        }
    }

    #[cfg(target_os = "linux")]
    fn display_directory(&self) -> (&GenerationDirectory, i32) {
        let files = self
            .guard_files
            .as_ref()
            .expect("supervised desktop directory");
        let leader = self.child.id().expect("unreaped desktop guardian PID") as i32;
        (files, leader)
    }
}

impl Drop for DesktopProcess {
    // formal: core — Apply the checked guardian close or anchored process-group signal. | desktop_lifecycle::desktop_drop_target
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            #[cfg(target_os = "linux")]
            let supervised = self.guard_files.is_some();
            #[cfg(not(target_os = "linux"))]
            let supervised = false;
            match desktop_drop_target(supervised, self.child.id()) {
                DesktopDropStep::CloseGuardian => {
                    // Closing this pipe hands custody back to the subreaper.
                    self.child.stdin.take();
                }
                DesktopDropStep::Signal(group) => {
                    // The retained unreaped child prevents group ID reuse.
                    unsafe { libc::kill(group, libc::SIGKILL) };
                }
                DesktopDropStep::Release => {}
            }
        }
    }
}

#[cfg(all(test, unix))]
pub(crate) mod tests;

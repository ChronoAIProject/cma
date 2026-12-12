//! The supervisor's side of the slot custodian: its wait status and the
//! close request sent through its pinned pidfd.

use super::Bridge;

impl Bridge {
    /// The spawned process's wait status, once the reaper has published it.
    pub(crate) async fn wait_exit_status(&self) -> Result<std::process::ExitStatus, String> {
        let mut reaped = self.reaped.clone();
        let result = reaped
            .wait_for(Option::is_some)
            .await
            .map_err(|_| "agent bridge reaper ended without a wait result".to_owned())?;
        result.as_ref().expect("reaper published a result").clone()
    }

    /// Why the custodian could not start the program, once its exit is
    /// observed. It exits at once in that case, so the wait is short.
    #[cfg(target_os = "linux")]
    pub(crate) async fn program_not_started(&self) -> Option<String> {
        let exit = std::time::Duration::from_secs(1);
        let status = tokio::time::timeout(exit, self.wait_exit_status()).await;
        let errno = crate::slot_custodian::not_started(status.ok()?.ok()?)?;
        let detail = "agent program could not be started";
        Some(match errno {
            0 => detail.to_owned(),
            errno => format!("{detail}: {}", std::io::Error::from_raw_os_error(errno)),
        })
    }

    /// Ask the custodian to close the slot's process tree. `immediate` skips
    /// its grace period. Returns `false` when the custodian was never pinned.
    #[cfg(target_os = "linux")]
    pub(crate) fn close_custodian(&self, immediate: bool) -> bool {
        let Some(custodian) = &self.custodian else {
            return false;
        };
        let request = if immediate {
            libc::SIGUSR1
        } else {
            libc::SIGTERM
        };
        // A stopped custodian handles the request only once continued.
        for signal in [libc::SIGCONT, request] {
            if let Err(error) = custodian.signal(signal) {
                tracing::warn!(%error, signal, "could not signal the slot custodian");
            }
        }
        true
    }
}

/// Close and reap a custodian that could not be pinned, then return the
/// refusal. Until it is reaped its PID cannot be reused, and the caller's
/// spawn gate keeps the adopted-child reaper away, so a signal by PID
/// reaches it. SIGUSR1 closes its tree at once; before its handlers exist
/// the default action ends it, and the program has not been started yet.
/// Keep the OS error that releases the writer only after proof of an empty tree.
#[cfg(target_os = "linux")]
pub(crate) fn refuse_unpinned(
    child: &mut tokio::process::Child,
    error: std::io::Error,
) -> std::io::Error {
    use crate::writer_process::slot_process_group::CUSTODIAN_CLOSE;

    tracing::warn!(%error, "could not pin the slot custodian");
    let Some(pid) = child.id().and_then(|pid| i32::try_from(pid).ok()) else {
        return std::io::Error::other(format!("unpinned slot custodian has no PID: {error}"));
    };
    for signal in [libc::SIGCONT, libc::SIGUSR1] {
        // SAFETY: kill sends one signal to this process's unreaped child.
        unsafe { libc::kill(pid, signal) };
    }
    let deadline = std::time::Instant::now() + CUSTODIAN_CLOSE;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if crate::slot_custodian::closed(status).is_ok() => return error,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            _ => break,
        }
    }
    std::io::Error::other(format!(
        "unpinned slot custodian did not prove its tree empty: {error}"
    ))
}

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

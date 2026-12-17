//! A call-local barrier between independent reads and runtime authority.
use tokio::sync::watch;

use crate::{AdapterError, Result};

/// Only read preparation may precede this barrier. No result may be cached or
/// shared with another inspection, and dropping the release refuses admission.
pub struct InspectionAdmission(Mode);

enum Mode {
    Ready,
    Pending(watch::Receiver<bool>),
    OwnerReopen,
    PublisherReopen,
    InitialInstall,
    ClaimedAgentStart,
}

pub struct InspectionRelease(watch::Sender<bool>);

impl InspectionAdmission {
    pub fn pending() -> (InspectionRelease, Self) {
        let (release, admission) = watch::channel(false);
        (InspectionRelease(release), Self(Mode::Pending(admission)))
    }

    pub fn ready() -> Self {
        Self(Mode::Ready)
    }

    /// Marks a ready inspection whose next effect is an owner-fenced reopen.
    pub fn owner_reopen() -> Self {
        Self(Mode::OwnerReopen)
    }

    /// Marks the publisher's admitted Runtime inspection before a fenced reopen.
    pub fn publisher_reopen() -> Self {
        Self(Mode::PublisherReopen)
    }

    /// Marks admitted inspection immediately before the first fenced Install.
    pub fn initial_install() -> Self {
        Self(Mode::InitialInstall)
    }

    /// Marks admitted inspection for a claimed Agent Start operation.
    pub fn claimed_agent_start() -> Self {
        Self(Mode::ClaimedAgentStart)
    }

    pub(crate) fn uses_consolidated_native_fallback(&self) -> bool {
        matches!(
            self.0,
            Mode::OwnerReopen
                | Mode::PublisherReopen
                | Mode::InitialInstall
                | Mode::ClaimedAgentStart
        )
    }

    pub(crate) fn is_ready(&self) -> bool {
        match &self.0 {
            Mode::Pending(receiver) => *receiver.borrow(),
            Mode::Ready
            | Mode::OwnerReopen
            | Mode::PublisherReopen
            | Mode::InitialInstall
            | Mode::ClaimedAgentStart => true,
        }
    }

    pub async fn wait(&self) -> Result<()> {
        let Mode::Pending(receiver) = &self.0 else {
            return Ok(());
        };
        receiver
            .clone()
            .wait_for(|ready| *ready)
            .await
            .map(|_| ())
            .map_err(|_| AdapterError::Rejected("runtime inspection was not admitted".into()))
    }
}

impl InspectionRelease {
    pub fn allow(self) {
        // The reader can already have failed or been cancelled. Admission does
        // not resurrect it or authorize a replacement operation.
        self.0.send_replace(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_explicit_ready_admission_never_waits() {
        let admission = InspectionAdmission::ready();
        assert!(admission.is_ready());
        admission.wait().await.unwrap();
    }

    #[tokio::test]
    async fn released_admission_survives_its_consumed_sender() {
        let (release, admission) = InspectionAdmission::pending();
        assert!(!admission.is_ready());
        release.allow();
        assert!(admission.is_ready());
        admission.wait().await.unwrap();
        admission.wait().await.unwrap();
    }

    #[tokio::test]
    async fn abandoned_admission_refuses_every_waiter() {
        let (release, admission) = InspectionAdmission::pending();
        drop(release);
        assert!(!admission.is_ready());
        assert!(admission.wait().await.is_err());
        assert!(admission.wait().await.is_err());
    }

    #[test]
    fn releasing_an_already_cancelled_reader_has_no_replacement_effect() {
        let (release, admission) = InspectionAdmission::pending();
        drop(admission);
        release.allow();
    }
}

//! A call-local barrier between independent reads and runtime authority.
use tokio::sync::watch;

use crate::error::{AdapterError, Result};
use crate::inspection_admission_rules::{
    InspectionMode, inspection_fallback, inspection_pending, inspection_ready,
};

/// Only read preparation may precede this barrier. No result may be cached or
/// shared with another inspection, and dropping the release refuses admission.
pub struct InspectionAdmission(Mode);

type Mode = InspectionMode<watch::Receiver<bool>>;

pub struct InspectionRelease(watch::Sender<bool>);

impl InspectionAdmission {
    // formal: blocked — Create the original held inspection admission and release. | Tokio watch channel | Initialize the watch to false and return its original receiver and unique sender. | inspection_admission::tests::released_admission_survives_its_consumed_sender
    pub fn pending() -> (InspectionRelease, Self) {
        let (release, admission) = watch::channel(false);
        (InspectionRelease(release), Self(Mode::Pending(admission)))
    }

    // formal: no decision — Construct explicit ready admission.
    pub fn ready() -> Self {
        Self(Mode::Ready)
    }

    /// Marks a ready inspection whose next effect is an owner-fenced reopen.
    // formal: no decision — Construct the original owner reopen admission.
    pub fn owner_reopen() -> Self {
        Self(Mode::OwnerReopen)
    }

    /// Marks the publisher's admitted Runtime inspection before a fenced reopen.
    // formal: no decision — Construct the original publisher reopen admission.
    pub fn publisher_reopen() -> Self {
        Self(Mode::PublisherReopen)
    }

    /// Marks admitted inspection immediately before the first fenced Install.
    // formal: no decision — Construct the original initial installation admission.
    pub fn initial_install() -> Self {
        Self(Mode::InitialInstall)
    }

    /// Marks admitted inspection for a claimed Agent Start operation.
    // formal: no decision — Construct the original claimed Agent Start admission.
    pub fn claimed_agent_start() -> Self {
        Self(Mode::ClaimedAgentStart)
    }

    // formal: core — Select native fallback for the actual original admission mode. | inspection_admission_rules::inspection_fallback
    pub fn uses_consolidated_native_fallback(&self) -> bool {
        inspection_fallback(&self.0)
    }

    // formal: blocked — Read readiness from the actual admission and preserve watch state. | Tokio watch borrow | inspection_pending selects the original receiver and inspection_ready decides on its actual observed value. | inspection_admission::tests::admission_modes_match_the_original_fallback_and_readiness
    pub fn is_ready(&self) -> bool {
        inspection_ready(inspection_pending(&self.0).map(|receiver| *receiver.borrow()))
    }

    // formal: blocked — Wait for the original pending inspection release. | Tokio watch wait | inspection_pending selects only the original receiver; cancellation of that sender returns the original rejection and immediate modes never wait. | inspection_admission::tests::abandoned_admission_refuses_every_waiter
    pub async fn wait(&self) -> Result<()> {
        let Some(receiver) = inspection_pending(&self.0) else {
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
    // formal: blocked — Release the original inspection admission. | Tokio watch send_replace | Publish true through the consumed original sender, without authorizing a replacement. | inspection_admission::tests::releasing_an_already_cancelled_reader_has_no_replacement_effect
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
    async fn admission_modes_match_the_original_fallback_and_readiness() {
        for (mode, fallback) in [
            (InspectionAdmission::ready(), false),
            (InspectionAdmission::owner_reopen(), true),
            (InspectionAdmission::publisher_reopen(), true),
            (InspectionAdmission::initial_install(), true),
            (InspectionAdmission::claimed_agent_start(), true),
        ] {
            assert_eq!(mode.uses_consolidated_native_fallback(), fallback);
            assert!(mode.is_ready());
            mode.wait().await.unwrap();
        }
        let (release, pending) = InspectionAdmission::pending();
        assert!(!pending.uses_consolidated_native_fallback());
        assert!(!pending.is_ready());
        release.allow();
        assert!(!pending.uses_consolidated_native_fallback());
        assert!(pending.is_ready());
    }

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

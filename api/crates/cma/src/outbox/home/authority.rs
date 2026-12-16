use super::*;

/// Supply the original allocation's lasting admission fence and retained provider authority.
/// The implementation must verify exact owner, Sandbox and effect custody.
#[async_trait::async_trait]
pub(crate) trait HomeRetirementAuthority: Send + Sync {
    async fn release_dispatched(
        &self,
        _debt: &DebtCandidate,
        _target: &crate::store::outbox_debts::DispatchedHome,
        _storage: &dyn HomeVolumeStore,
        _current: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<layer3_adapter::HomeFinalityReceipt, HomeReleaseFailure> {
        Err(proof_unavailable())
    }

    async fn fence_allocator(
        &self,
        debt: &DebtCandidate,
        target: &HomeReleaseTarget,
        effect: &str,
        current: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<(), HomeReleaseFailure>;

    /// Qualify every recorded source, including a binding or reservation without a home.
    /// An absent document or unqualified provider lookup supplies no release authority.
    async fn recover_migrated(
        &self,
        debt: &DebtCandidate,
        recorded: &Document,
    ) -> Result<RecoveredHome, HomeReleaseFailure>;

    /// Keep new provider identities across lost replies, member handoff and retries.
    /// Read back any earlier discovery and refuse conflicting identities.
    async fn checkpoint_cleanup(
        &self,
        claim: &ClaimToken,
        effect: &str,
        prior: &NativePoolCleanup,
        observed: &NativePoolCleanup,
    ) -> Result<NativePoolCleanup, HomeReleaseFailure>;

    async fn observe_retirement_usage(
        &self,
        _debt: &DebtCandidate,
        _claim: &ClaimToken,
        _pools: &dyn NativePoolControl,
        _origin: &NativePoolHomeOrigin,
    ) -> Result<(), HomeReleaseFailure> {
        Ok(())
    }
}

pub(crate) struct RecoveredHome {
    pub target: HomeReleaseTarget,
    pub reservation_operation: Option<String>,
}

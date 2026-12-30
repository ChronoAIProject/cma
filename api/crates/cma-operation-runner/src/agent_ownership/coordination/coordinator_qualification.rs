//! Capture only authority already held by this process.

use super::{
    super::{authority::ReceiverCancellation, transport::QualificationRevoke, MaintenancePolicy},
    Authority, OwnershipCoordinator, OwnershipToken,
};
use crate::agent_ownership::coordination::qualification::{agent_digest, ReceiverRevokeQualification};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use tokio::time::Instant;

/// The original local authority. This handle cannot be retargeted or reused.
pub struct CapturedOwner(Arc<Authority>);

impl CapturedOwner {
    pub fn agent_digest(&self) -> [u8; 32] {
        agent_digest(&self.0.token.agent_id)
    }

    pub fn matches(&self, authority: &Arc<Authority>) -> bool {
        Arc::ptr_eq(&self.0, authority) && self.0.is_current()
    }

    pub fn cancel(self) -> bool {
        self.0.cancel_receiver() == ReceiverCancellation::CancelledWhileLive
    }

    pub fn confirmed_receiver_digest(&self) -> Option<[u8; 32]> {
        let authority = &self.0;
        if authority.policy != MaintenancePolicy::ContainFailures || !authority.is_current() {
            return None;
        }
        let registered = authority.receivers.lock().unwrap();
        let confirmed = authority.confirmed_receivers.lock().unwrap();
        let mut receivers = confirmed
            .iter()
            .filter(|receiver| registered.contains_key(*receiver));
        let receiver = receivers.next()?;
        if receivers.next().is_some() {
            return None;
        }
        Some(Sha256::digest(receiver.as_bytes()).into())
    }

    pub fn arm_receiver_revoke(
        &self,
        receiver_digest: [u8; 32],
        fault: Arc<dyn ReceiverRevokeQualification>,
    ) -> bool {
        let authority = &self.0;
        if authority.policy != MaintenancePolicy::ContainFailures || !authority.is_current() {
            return false;
        }
        let registered = authority.receivers.lock().unwrap();
        let confirmed = authority.confirmed_receivers.lock().unwrap();
        let Some(receiver) = confirmed.iter().find(|receiver| {
            registered.contains_key(*receiver)
                && <[u8; 32]>::from(Sha256::digest(receiver.as_bytes())) == receiver_digest
        }) else {
            return false;
        };
        let mut registration = authority.qualification_revoke.lock().unwrap();
        if !authority.is_current()
            || registration
                .as_ref()
                .is_some_and(|entry| entry.fault.strong_count() > 0)
        {
            return false;
        }
        *registration = Some(QualificationRevoke {
            receiver: receiver.clone(),
            fault: Arc::downgrade(&fault),
        });
        true
    }
}

impl OwnershipCoordinator {
    pub async fn capture_qualification_owner(
        &self,
        token: &OwnershipToken,
    ) -> Option<CapturedOwner> {
        if token.instance_id != self.instance_id || !self.is_ready() {
            return None;
        }
        let local = self.owned.lock().unwrap();
        let authority = local.get(&token.agent_id)?.authority.as_ref()?;
        (self.is_ready() && authority.token == *token && authority.is_current())
            .then(|| CapturedOwner(Arc::clone(authority)))
    }
}

impl OwnershipCoordinator {
    pub async fn capture_qualification_owner_digest(
        &self,
        selected_agent: [u8; 32],
        selected_owner: [u8; 32],
    ) -> Option<CapturedOwner> {
        if !self.is_ready() {
            return None;
        }
        let local = self.owned.lock().unwrap();
        if !self.is_ready() {
            return None;
        }
        local
            .values()
            .filter_map(|slot| slot.authority.as_ref())
            .find(|authority| {
                authority.token.instance_id == self.instance_id
                    && authority.is_current()
                    && agent_digest(&authority.token.agent_id) == selected_agent
                    && qualification_owner_digest(&authority.token) == selected_owner
            })
            .map(|authority| CapturedOwner(Arc::clone(authority)))
    }

    pub fn attach_qualification_renewal(
        &self,
        hook: Arc<dyn crate::agent_ownership::coordination::qualification::RenewalHook>,
    ) -> bool {
        self.qualification_renewal.set(hook).is_ok()
    }
}

/// Encode the current ownership token without exporting any of its raw fields.
pub fn qualification_owner_digest(token: &OwnershipToken) -> [u8; 32] {
    let mut digest = Sha256::new();
    digest.update(b"cma-qualification/owner/v1\0");
    digest.update(agent_digest(&token.agent_id));
    digest.update((token.instance_id.len() as u64).to_be_bytes());
    digest.update(token.instance_id.as_bytes());
    digest.update(token.epoch.to_be_bytes());
    digest.update(token.protocol.to_be_bytes());
    digest.finalize().into()
}

/// Validate the selected result with the coordinator's original token and time basis.
#[derive(Clone, Copy)]
pub struct RenewalWindow {
    pub(super) started: Instant,
    pub(super) now_ms: i64,
}

impl RenewalWindow {
    pub fn accepts(&self, token: &OwnershipToken, lease: &super::super::OwnershipLease) -> bool {
        super::require_same_token(token, lease).is_ok()
            && super::deadline(self.started, self.now_ms, lease.expires_at_ms).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_ownership::coordination::test_support::MemoryOwnershipStore;
    use cma_types::AgentId;
    use cma_sandbox_adapter::owner_protocol::{ReceiverRevocation, TransportAuthority};
    use cma_sandbox_contract::owner_protocol::RevokeQualificationFault;

    struct Receiver(&'static str);

    #[async_trait::async_trait]
    impl ReceiverRevocation for Receiver {
        fn identity(&self) -> String {
            self.0.to_owned()
        }

        async fn revoke(&self) -> cma_sandbox_adapter::Result<()> {
            Ok(())
        }
    }

    struct Fault(RevokeQualificationFault);

    impl ReceiverRevokeQualification for Fault {
        fn consume(&self) -> Option<RevokeQualificationFault> {
            Some(self.0)
        }
    }

    #[tokio::test(start_paused = true)]
    async fn revoke_fault_stays_with_the_confirmed_receiver_and_original_authority() {
        let store = MemoryOwnershipStore::default();
        let make_owner = |agent: &str| {
            Authority::with_store_policy(
                OwnershipToken {
                    agent_id: AgentId(agent.into()),
                    instance_id: "fixture-instance".into(),
                    epoch: 1,
                    protocol: 1,
                },
                Instant::now() + std::time::Duration::from_secs(15),
                store.client(),
                MaintenancePolicy::ContainFailures,
                None,
            )
        };
        let old = make_owner("old");
        let next = make_owner("next");
        for owner in [&old, &next] {
            owner
                .register_receiver(Arc::new(Receiver("exact")))
                .unwrap();
            owner
                .register_receiver(Arc::new(Receiver("other")))
                .unwrap();
        }
        let exact_digest = Sha256::digest(b"exact").into();
        let first = Arc::new(Fault(RevokeQualificationFault::Stale));
        let selected = CapturedOwner(old.clone());
        assert_eq!(selected.confirmed_receiver_digest(), None);
        assert!(!selected.arm_receiver_revoke(exact_digest, first.clone()));
        old.receiver_confirmed("exact");
        next.receiver_confirmed("exact");
        assert_eq!(selected.confirmed_receiver_digest(), Some(exact_digest));
        assert!(!selected.arm_receiver_revoke(Sha256::digest(b"other").into(), first.clone()));
        assert!(selected.arm_receiver_revoke(exact_digest, first.clone()));
        old.revoke();
        assert_eq!(old.qualification_revoke_fault("other"), None);
        assert_eq!(
            old.qualification_revoke_fault("exact"),
            Some(RevokeQualificationFault::Stale)
        );
        assert_eq!(next.qualification_revoke_fault("exact"), None);
        drop(first);
        let second = Arc::new(Fault(RevokeQualificationFault::Invalid));
        assert!(CapturedOwner(next.clone()).arm_receiver_revoke(exact_digest, second.clone()));
        assert_eq!(old.qualification_revoke_fault("exact"), None);
        assert_eq!(
            next.qualification_revoke_fault("exact"),
            Some(RevokeQualificationFault::Invalid)
        );
    }
}

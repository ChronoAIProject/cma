use cma_sandbox_adapter::hosted_acp_watch::{self, ProgressAdmission};
use crate::ingress_budget::{
    observation::DeliveryWatchReceiver, AdmissionRefusal, AdmittedWatchSender, IngressClass,
    IngressOwnershipPolicy,
};
use tokio::sync::watch;

#[repr(transparent)]
#[derive(Clone)]
pub(in crate::hosted) struct WatchOwner<T: Copy>(AdmittedWatchSender<T>);

pub(in crate::hosted) type ProgressSender<T> = hosted_acp_watch::ProgressSender<T, WatchOwner<T>>;

impl<T: Copy> ProgressAdmission<T> for WatchOwner<T> {
    type Policy = IngressOwnershipPolicy;
    type Receiver = DeliveryWatchReceiver<T>;
    type Error = AdmissionRefusal;

    // formal: blocked — Allocate the original watch at the original data class. | Tokio and ingress budget | Call the same typed owner and preserve its error and receipt. | hosted::acp::ingress::watch_tests::observers_outlive_the_bridge_without_releasing_watch_storage
    fn reserve_progress(initial: T, policy: &Self::Policy) -> Result<Self, Self::Error> {
        AdmittedWatchSender::channel(policy, IngressClass::Data, initial).map(|(sender, _)| Self(sender))
    }

    // formal: no decision — Forward the same update to the original admitted watch.
    fn replace(&self, value: T) {
        self.0.send_replace(value);
    }

    // formal: no decision — Forward the original callback without pre-evaluating it.
    fn modify(&self, update: impl FnOnce(&mut T) -> bool) {
        self.0.send_if_modified(update);
    }

    // formal: no decision — Preserve the original observer and its held admission.
    fn subscribe(&self) -> Self::Receiver {
        DeliveryWatchReceiver::Admitted(self.0.subscribe())
    }

    // formal: no decision — Wrap the exact uncharged observer in the existing variant.
    fn legacy(receiver: watch::Receiver<T>) -> Self::Receiver {
        DeliveryWatchReceiver::Legacy(receiver)
    }
}

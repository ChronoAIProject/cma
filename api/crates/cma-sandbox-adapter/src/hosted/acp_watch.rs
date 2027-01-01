use super::acp_watch_policy::{legacy_watch_receiver, WatchReceiverSource};
use tokio::sync::watch;

/// The original caller supplies its typed receipt and recipient for admitted watches.
pub trait ProgressAdmission<T: Copy>: Clone {
    type Policy;
    type Receiver;
    type Error;

    fn reserve_progress(initial: T, policy: &Self::Policy) -> Result<Self, Self::Error>;
    fn replace(&self, value: T);
    fn modify(&self, update: impl FnOnce(&mut T) -> bool);
    fn subscribe(&self) -> Self::Receiver;
    fn legacy(receiver: watch::Receiver<T>) -> Self::Receiver;
}

#[derive(Clone)]
pub enum ProgressSender<T: Copy, A> {
    Legacy(watch::Sender<T>),
    Admitted(A),
}

impl<T: Copy, A: ProgressAdmission<T>> ProgressSender<T, A> {
    // formal: blocked — Retain live admitted watch custody through construction. | Tokio and typed ingress watch | Select the original policy and admit before publishing the handle. | hosted::acp::ingress::watch_tests::observers_outlive_the_bridge_without_releasing_watch_storage
    pub fn new(
        initial: T,
        policy: Option<&A::Policy>,
    ) -> Result<Self, A::Error> {
        match policy {
            Some(policy) => A::reserve_progress(initial, policy).map(Self::Admitted),
            None => Ok(Self::Legacy(watch::channel(initial).0)),
        }
    }

    // formal: blocked — Update the same original watch sender. | Tokio watch sender | Replace the value once without changing its admitted storage. | hosted::acp::ingress::watch_tests::observers_outlive_the_bridge_without_releasing_watch_storage
    pub fn send_replace(&self, value: T) {
        match self {
            Self::Legacy(sender) => {
                sender.send_replace(value);
            }
            Self::Admitted(sender) => sender.replace(value),
        }
    }

    // formal: blocked — Preserve the original change callback and notification. | Tokio watch sender | Dispatch the supplied closure to the held sender once. | hosted::acp::ingress::watch_tests::observers_outlive_the_bridge_without_releasing_watch_storage
    pub fn send_if_modified(&self, update: impl FnOnce(&mut T) -> bool) {
        match self {
            Self::Legacy(sender) => {
                sender.send_if_modified(update);
            }
            Self::Admitted(sender) => sender.modify(update),
        }
    }

    // formal: blocked — Return the matching observer with the original held receipt. | Tokio watch sender and typed ingress | Subscribe to the same sender and retain its admission through observation. | hosted::acp::ingress::watch_tests::observers_outlive_the_bridge_without_releasing_watch_storage
    pub fn observe(&self) -> A::Receiver {
        match self {
            Self::Legacy(sender) => A::legacy(sender.subscribe()),
            Self::Admitted(sender) => sender.subscribe(),
        }
    }

    // formal: blocked — Return an uncharged observer only from the legacy sender. | Tokio watch sender | Carry the actual optional legacy sender through the checked projection. | hosted::acp::ingress::watch_tests::observers_outlive_the_bridge_without_releasing_watch_storage
    pub fn legacy_receiver(&self) -> Option<watch::Receiver<T>> {
        legacy_watch_receiver(match self {
            Self::Legacy(sender) => WatchReceiverSource::Legacy(sender),
            Self::Admitted(_) => WatchReceiverSource::Admitted,
        }).map(watch::Sender::subscribe)
    }
}

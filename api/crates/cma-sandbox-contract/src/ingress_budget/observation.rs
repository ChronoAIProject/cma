//! Delivery watches preserve storage custody through the input wait.

use tokio::{sync::watch, time::Instant};

use super::{AdmittedConversationSettingsSupport, AdmittedWatchReceiver, SharedOwned};

/// Erase only the source's concrete type, preserving its original allocation
/// and custody. Arc unsizing adds no wrapper allocation or raw owner escape.
impl<T: AdmittedConversationSettingsSupport + 'static> From<SharedOwned<T>>
    for SharedOwned<dyn AdmittedConversationSettingsSupport>
{
    fn from(source: SharedOwned<T>) -> Self {
        Self {
            value: source.value,
            storage: source.storage,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct DeliveryObservation {
    pub(crate) progress: Option<DeliveryWatchReceiver<u64>>,
    pub(crate) history: Option<DeliveryWatchReceiver<Option<Instant>>>,
}

impl DeliveryObservation {
    /// Keep the original typed watch and its owner in the delivery observation.
    // formal: no decision — Store the exact supplied progress and history receivers.
    pub fn from_watches(
        progress: Option<DeliveryWatchReceiver<u64>>,
        history: Option<DeliveryWatchReceiver<Option<Instant>>>,
    ) -> Self {
        Self { progress, history }
    }

    pub fn admitted(
        progress: Option<AdmittedWatchReceiver<u64>>,
        history: Option<AdmittedWatchReceiver<Option<Instant>>>,
    ) -> Self {
        Self {
            progress: progress.map(DeliveryWatchReceiver::Admitted),
            history: history.map(DeliveryWatchReceiver::Admitted),
        }
    }

    pub fn admitted_progress(&self) -> Option<AdmittedWatchReceiver<u64>> {
        self.progress.as_ref()?.admitted()
    }

    pub fn admitted_history(&self) -> Option<AdmittedWatchReceiver<Option<Instant>>> {
        self.history.as_ref()?.admitted()
    }

    pub(crate) fn legacy(
        progress: Option<watch::Receiver<u64>>,
        history: Option<watch::Receiver<Option<Instant>>>,
    ) -> Self {
        Self {
            progress: progress.map(DeliveryWatchReceiver::Legacy),
            history: history.map(DeliveryWatchReceiver::Legacy),
        }
    }
}

#[derive(Clone, Debug)]
pub enum DeliveryWatchReceiver<T: Copy> {
    Legacy(watch::Receiver<T>),
    Admitted(AdmittedWatchReceiver<T>),
}

impl<T: Copy> DeliveryWatchReceiver<T> {
    pub fn latest(&self) -> T {
        match self {
            Self::Legacy(receiver) => *receiver.borrow(),
            Self::Admitted(receiver) => receiver.latest(),
        }
    }

    pub fn take_latest(&mut self) -> T {
        match self {
            Self::Legacy(receiver) => *receiver.borrow_and_update(),
            Self::Admitted(receiver) => receiver.take_latest(),
        }
    }

    pub async fn changed(&mut self) -> Result<(), watch::error::RecvError> {
        match self {
            Self::Legacy(receiver) => receiver.changed().await,
            Self::Admitted(receiver) => receiver.changed().await,
        }
    }

    fn admitted(&self) -> Option<AdmittedWatchReceiver<T>> {
        match self {
            Self::Legacy(_) => None,
            Self::Admitted(receiver) => Some(receiver.clone()),
        }
    }
}

#[cfg(test)]
#[path = "observation_tests.rs"]
mod tests;

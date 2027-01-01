//! Passive receiver for the Recorder’s content-free head hint.

use std::sync::Arc;
use tokio::sync::watch;

pub struct AgentHeadSubscription {
    receiver: watch::Receiver<()>,
    _sender: Arc<watch::Sender<()>>,
}

impl AgentHeadSubscription {
    // formal: no decision — Subscribe to the supplied watch sender and retain that same sender for this receiver.
    pub fn from_sender(sender: Arc<watch::Sender<()>>) -> Self {
        Self {
            receiver: sender.subscribe(),
            _sender: sender,
        }
    }

    // formal: no decision — Await the original receiver's next change.
    pub async fn recv(&mut self) -> Result<(), watch::error::RecvError> {
        self.receiver.changed().await
    }
}

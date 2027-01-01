use std::sync::Arc;
use tokio::time::Instant;

use super::{AgentLivePublisher, AgentLiveSubscription, LiveFrame};
use crate::agent_ownership::{Authority, OwnershipCoordinator, OwnershipToken};

#[derive(Clone)]
pub struct AgentLiveInterruption {
    pub owner: OwnershipToken,
    pub deadline: Instant,
}

#[derive(Clone)]
pub struct AgentLiveAttachment {
    authority: Arc<Authority>,
    coordinator: Arc<OwnershipCoordinator>,
}

impl AgentLiveAttachment {
    // formal: no decision — Borrow the owner token retained by the attachment.
    pub fn owner(&self) -> &OwnershipToken {
        &self.authority.token
    }

    // formal: no decision — Borrow the original attachment authority.
    pub fn authority(&self) -> &Authority {
        &self.authority
    }

    // formal: no decision — Borrow the original attachment coordinator.
    pub fn coordinator(&self) -> &OwnershipCoordinator {
        &self.coordinator
    }
}

impl AgentLivePublisher {
    // formal: no decision — Publish the exact new attachment in the current watch lane.
    pub fn attached(&self, authority: Arc<Authority>, coordinator: Arc<OwnershipCoordinator>) {
        self.attachment.send_replace(Some(AgentLiveAttachment {
            authority,
            coordinator,
        }));
    }

    // formal: no decision — Publish the original owner and interruption deadline.
    pub fn interrupted(&self, owner: OwnershipToken, deadline: Instant) {
        let _ = self
            .sender
            .send(LiveFrame::Interrupted(AgentLiveInterruption {
                owner,
                deadline,
            }));
    }
}

impl AgentLiveSubscription {
    // formal: no decision — Borrow the optional attachment observation without acknowledging a change.
    pub fn attachment(&self) -> Option<tokio::sync::watch::Ref<'_, Option<AgentLiveAttachment>>> {
        Some(self.attachment.as_ref()?.borrow())
    }

    // formal: no decision — Wait on the existing watch using the caller's selection and forward absence on close.
    pub async fn wait_for_attachment(
        &mut self,
        select: impl FnMut(&Option<AgentLiveAttachment>) -> bool + Send,
    ) -> Option<AgentLiveAttachment> {
        let observer = self.attachment.as_mut()?;
        let value = observer.wait_for(select).await.ok()?;
        value.clone()
    }
}

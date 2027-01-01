use super::*;
use cma_sandbox_adapter::hosted_provider_desktop_control::Authority;

pub(super) struct Control {
    transport: ProviderHostedControlTransport,
    captured: Captured,
    state: Mutex<Authority>,
}

impl Control {
    pub(super) fn new(
        transport: ProviderHostedControlTransport,
        captured: Captured,
        owner: DesktopOwnership,
        until: Instant,
    ) -> Self {
        Self {
            transport,
            captured,
            state: Mutex::new(Authority::new(owner, until)),
        }
    }
}

#[async_trait::async_trait]
impl DesktopOwnershipControl for Control {
    async fn ownership_challenge(&self) -> crate::Result<DesktopOwnershipChallenge> {
        let mut state = self.state.lock().await;
        if !state.is_live() {
            return Err(refused());
        }
        let started = Instant::now();
        let request = DesktopChallengeRequest {
            sandbox_id: state.owner.sandbox_id.clone(),
            runtime_id: state.owner.runtime_id.clone(),
            previous: Some(state.owner.clone()),
        };
        let challenge: DesktopOwnershipChallenge = bounded(
            state.until.min(started + Duration::from_secs(3)),
            self.captured
                .exchange(&self.transport, "challenge", &request),
        )
        .await?;
        let until = deadline(started, &challenge)?;
        if !state.remember_challenge(&challenge, until) {
            return Err(refused());
        }
        Ok(challenge)
    }

    async fn renew_ownership(
        &self,
        owner: &DesktopOwnership,
        challenge: &DesktopOwnershipChallenge,
    ) -> crate::Result<()> {
        owner.validate()?;
        let mut state = self.state.lock().await;
        if !state.allows_renewal(owner) {
            return Err(refused());
        }
        let until = state.take_challenge(challenge).ok_or_else(refused)?;
        let request = DesktopConfirmation {
            ownership: owner.clone(),
            nonce: challenge.nonce.clone(),
        };
        let reply: DesktopAcknowledgement = bounded(
            state.until.min(until),
            self.captured.exchange(&self.transport, "confirm", &request),
        )
        .await?;
        if reply.ownership != *owner {
            return Err(refused());
        }
        state.renew(owner.clone(), until);
        Ok(())
    }

    async fn revoke_ownership(&self, owner: &DesktopOwnership) -> crate::Result<()> {
        owner.validate()?;
        let mut state = self.state.lock().await;
        if !same_session(&state.owner, owner) {
            return Err(refused());
        }
        state.retire();
        let reply: DesktopAcknowledgement = bounded(
            Instant::now() + Duration::from_secs(2),
            self.captured.exchange(&self.transport, "revoke", owner),
        )
        .await?;
        if reply.ownership != *owner {
            return Err(refused());
        }
        Ok(())
    }
}

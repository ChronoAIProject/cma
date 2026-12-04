use super::{AdapterError, HostedAdapter, RuntimeHandle, RuntimeState};
use crate::file_read_diagnostics::{measure, Stage};

impl HostedAdapter {
    pub(in crate::hosted::adapter) async fn inspect_runtime_status(
        &self,
        handle: &RuntimeHandle,
    ) -> crate::Result<crate::RuntimeStatus> {
        let state = self.known_state(handle).await?;
        self.inspect_status_with_state(handle, &state, false).await
    }

    pub(super) async fn inspect_status_with_state(
        &self,
        handle: &RuntimeHandle,
        state: &RuntimeState,
        exact: bool,
    ) -> crate::Result<crate::RuntimeStatus> {
        let home = state
            .home_volume
            .as_ref()
            .ok_or_else(|| AdapterError::Unsupported("runtime has no persistent home".into()))?;
        crate::reopen_diagnostics::measure(
            "pre_status_home",
            measure(Stage::HomeBeforeStatus, self.verify_home(home)),
        )
        .await?;
        if exact {
            self.require_adopted_state(handle, state).await?;
        }
        let request = crate::RuntimeStatusRequest {
            sandbox_id: state.provision.sandbox_id.clone(),
            generation: state.provision.generation,
            home_identity: home.identity()?,
        };
        let response = crate::reopen_diagnostics::measure(
            "status_exchange",
            self.exchange(
                handle,
                crate::wire::RequestFrame::RuntimeStatus(request.clone()),
            ),
        )
        .await?;
        let crate::wire::ResponseFrame::RuntimeStatus(status) = response else {
            return Err(AdapterError::unexpected_reply("runtime status"));
        };
        status.validate_for(&request)?;
        crate::reopen_diagnostics::measure(
            "post_status_home",
            measure(Stage::HomeAfterStatus, self.verify_home(home)),
        )
        .await?;
        if exact {
            self.require_adopted_state(handle, state).await?;
        }
        Ok(status)
    }

    pub(in crate::hosted::adapter) async fn inspect_prepared_agent_status(
        &self,
        handle: &RuntimeHandle,
        request: &crate::PreparedAgentStatusRequest,
    ) -> crate::Result<crate::PreparedAgentStatus> {
        request.validate()?;
        let state = self.known_state(handle).await?;
        let home = state
            .home_volume
            .as_ref()
            .ok_or_else(|| AdapterError::Unsupported("runtime has no persistent home".into()))?;
        if request.sandbox_id != state.provision.sandbox_id
            || request.generation != state.provision.generation
            || request.home_identity != home.identity()?
        {
            return Err(AdapterError::AccessRevoked);
        }
        self.verify_home(home).await?;
        self.require_adopted_state(handle, &state).await?;
        let response = self
            .exchange(
                handle,
                crate::wire::RequestFrame::PreparedAgentStatus(request.clone()),
            )
            .await?;
        let crate::wire::ResponseFrame::PreparedAgentStatus(status) = response else {
            return Err(AdapterError::unexpected_reply("prepared agent status"));
        };
        status.validate_for(request)?;
        self.verify_home(home).await?;
        self.require_adopted_state(handle, &state).await?;
        Ok(status)
    }

    pub(super) async fn require_adopted_state(
        &self,
        handle: &RuntimeHandle,
        expected: &RuntimeState,
    ) -> crate::Result<()> {
        if self.states.lock().await.get(handle) == Some(expected) {
            Ok(())
        } else {
            Err(AdapterError::Unavailable(
                "runtime adoption state was superseded".into(),
            ))
        }
    }
}

use super::*;

impl HostedAdapter {
    pub(super) async fn exchange(
        &self,
        handle: &RuntimeHandle,
        frame: RequestFrame,
    ) -> crate::Result<ResponseFrame> {
        let operation = frame.operation();
        let response = self.backend.exchange(handle, frame).await?;
        if let ResponseFrame::Failure(failure) = response {
            if failure.operation != operation {
                return Err(AdapterError::unexpected_reply(operation_name(operation)));
            }
            return Err(failure_error(failure));
        }
        if response_operation(&response) != operation {
            return Err(AdapterError::unexpected_reply(operation_name(operation)));
        }
        Ok(response)
    }

    pub(super) async fn verify_mutation_target<T>(
        &self,
        handle: &RuntimeHandle,
        request: &crate::wire::FencedRequest<T>,
    ) -> crate::Result<RuntimeState> {
        let provenance = request.provenance.as_ref().ok_or_else(|| {
            AdapterError::Rejected("runtime mutation requires receiver provenance".into())
        })?;
        if provenance.originating_fence == 0
            || provenance.originating_fence > request.authority_fence
        {
            return Err(AdapterError::Rejected(
                "invalid runtime mutation authority".into(),
            ));
        }
        let state = self.known_state(handle).await?;
        let expected = &provenance.runtime;
        if expected.sandbox_id != state.provision.sandbox_id
            || expected.generation != state.provision.generation
        {
            return Err(AdapterError::AccessRevoked);
        }
        if let Some(home) = &state.home_volume {
            if expected.home_identity != home.identity()? {
                return Err(AdapterError::AccessRevoked);
            }
            self.verify_home(home).await?;
        }
        Ok(state)
    }

    pub(super) async fn inspect_mutation_receiver<T>(
        &self,
        handle: &RuntimeHandle,
        request: &crate::wire::FencedRequest<T>,
    ) -> crate::Result<crate::RuntimeStatus> {
        let receiver = &request
            .provenance
            .as_ref()
            .ok_or_else(|| {
                AdapterError::Rejected("runtime mutation requires receiver provenance".into())
            })?
            .runtime;
        let status = self.inspect_runtime_status(handle).await?;
        if receiver.sandbox_id != status.sandbox_id
            || receiver.generation != status.generation
            || receiver.home_identity != status.home_identity
            || receiver.boot_id != status.boot_id
        {
            return Err(AdapterError::AccessRevoked);
        }
        Ok(status)
    }

    pub(in crate::hosted) async fn validate_options(
        &self,
        handle: &RuntimeHandle,
        options: &crate::RuntimeOptions,
    ) -> crate::Result<()> {
        let state = self.known_state(handle).await?;
        if options.own_credential != state.own_credential {
            return Err(AdapterError::Rejected(
                "agent credential mode differs from its sandbox".into(),
            ));
        }
        if options.slot.0.trim().is_empty()
            || !options.working_directory.starts_with('/')
            || !options.home_directory.starts_with('/')
        {
            return Err(AdapterError::Rejected(
                "agent slot, working directory, and home directory are required".into(),
            ));
        }
        Ok(())
    }
}

pub(super) fn require_mutation_receipt(
    expected_fence: u64,
    expected_id: &str,
    actual_fence: u64,
    actual_id: &str,
) -> crate::Result<()> {
    if expected_fence != actual_fence || expected_id != actual_id {
        return Err(AdapterError::Rejected(
            "runtime receipt changed mutation authority or operation identity".into(),
        ));
    }
    Ok(())
}

pub(super) fn valid_path_component(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && !value.starts_with('.')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

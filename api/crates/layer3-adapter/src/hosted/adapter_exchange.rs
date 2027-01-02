use super::*;

use cma_sandbox_adapter::hosted_mutation_authority::{
    mutation_origin, mutation_receipt_matches, retained_home_matches, retained_target,
    MutationOrigin, RetainedTarget,
};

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

    // formal: blocked — Read retained runtime state and decode its optional Home identity for the original mutation. | Async state lookup and Home identity decoding | Apply mutation_origin before the state read, then retained_target and retained_home_matches to the actual retained values. | hosted::receipt_tests::mutation_authority_refuses_before_dispatch
    pub(super) async fn verify_mutation_target<T>(
        &self,
        handle: &RuntimeHandle,
        request: &crate::wire::FencedRequest<T>,
    ) -> crate::Result<RuntimeState> {
        let provenance = request
            .provenance
            .as_ref()
            .map(|provenance| (provenance.originating_fence, &provenance.runtime));
        let expected = match mutation_origin(provenance, request.authority_fence) {
            MutationOrigin::Missing => {
                return Err(AdapterError::Rejected(
                    "runtime mutation requires receiver provenance".into(),
                ));
            }
            MutationOrigin::Invalid => {
                return Err(AdapterError::Rejected(
                    "invalid runtime mutation authority".into(),
                ));
            }
            MutationOrigin::Receiver(receiver) => receiver,
        };
        let state = self.known_state(handle).await?;
        match retained_target(
            (expected.sandbox_id.as_str(), expected.generation),
            (
                state.provision.sandbox_id.as_str(),
                state.provision.generation,
            ),
            state.home_volume.as_deref(),
        ) {
            RetainedTarget::Changed => return Err(AdapterError::AccessRevoked),
            RetainedTarget::NoHome => {}
            RetainedTarget::VerifyHome(home) => {
                let observed = home.identity()?;
                if !retained_home_matches(&expected.home_identity, &observed) {
                    return Err(AdapterError::AccessRevoked);
                }
            }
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

// formal: blocked — Translate the checked receipt comparison into the original adapter result. | Cross-crate mutation_receipt_matches and AdapterError | Pass the unmodified expected and returned fence and operation ID to the checked rule. | hosted::receipt_tests::mutation_receipt_rejects_changed_fence_or_operation
pub(super) fn require_mutation_receipt(
    expected_fence: u64,
    expected_id: &str,
    actual_fence: u64,
    actual_id: &str,
) -> crate::Result<()> {
    if !mutation_receipt_matches((expected_fence, expected_id), (actual_fence, actual_id)) {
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

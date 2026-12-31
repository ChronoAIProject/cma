use super::invalid;
use crate::sandbox::ProviderRequest;
use crate::sandbox::{Sandbox, SandboxModelError, SandboxStatus};
use cma_types::seconds_from_rfc3339;

impl<Request: ProviderRequest> Sandbox<Request> {
    pub fn validate_custom_runtime(&self) -> Result<(), SandboxModelError> {
        let Some(state) = self.lifecycle.custom_runtime.as_ref() else {
            return Ok(());
        };
        state.migration.validate_for(self)?;
        if state.source_generation == 0
            || state.source_generation > self.lifecycle.runtime_generation_high_water
            || state.migration.expected_image == state.migration.target_image
            || state
                .completed_at
                .as_deref()
                .is_some_and(|at| seconds_from_rfc3339(at).is_none())
            || state.effective_image
                != if state.completed_at.is_some() {
                    &state.migration.target_image
                } else {
                    &state.migration.expected_image
                }
                .as_str()
        {
            return Err(invalid());
        }
        let pending = state.completed_at.is_none();
        let request = self.runtime_update_request();
        if pending
            && request.is_none_or(|request| {
                request.automatic
                    || request.target_version != state.migration.target_image
                    || request.completed_at.is_some()
            })
        {
            return Err(invalid());
        }
        // Neither a later default nor an unrelated lifecycle operation may turn
        // retained custom authority into permission for another repository/pin.
        if self.admitted_runtime_update_target().is_some_and(|target| {
            target != state.effective_image && (!pending || target != state.migration.target_image)
        }) {
            return Err(invalid());
        }
        if let Some(binding) = self.retained_runtime_binding() {
            let authority = state
                .migration
                .origin
                .home
                .receipt
                .native_authority
                .as_ref()
                .ok_or_else(invalid)?;
            let name = authority
                .claim
                .sandbox_name
                .as_deref()
                .ok_or_else(invalid)?;
            if binding.runtime_id != format!("agent-sandbox:{name}:{}", authority.sandbox_uid) {
                return Err(invalid());
            }
            if binding.runtime_version != state.effective_image
                && !(pending
                    && binding.runtime_version == state.migration.target_image
                    && (self.admitted_runtime_update_target()
                        == Some(state.migration.target_image.as_str())
                        || matches!(
                            self.status,
                            SandboxStatus::Failed
                                | SandboxStatus::Retiring
                                | SandboxStatus::Retired
                        ))
                    && request.is_some_and(|request| request.started_at.is_some())
                    && binding
                        .provision_generation
                        .is_some_and(|generation| generation > state.source_generation))
            {
                return Err(invalid());
            }
        }
        Ok(())
    }
}

//! Typed Layer 3 binding for the native runtime recovery transport.
use cma_sandbox_adapter::runtime_recovery::{self, RecoveryCommand, RecoveryError};
use kube::ResourceExt;

use super::{api_error, model, rejected, unavailable, AgentSandboxClient};
use crate::hosted::RuntimeRecoveryCommand;
use crate::{Result, RuntimeHandle, RuntimeTermination};

impl AgentSandboxClient {
    // formal: core — Resolve the retained Sandbox and supply its existing Pod ownership check. | cma_sandbox_adapter::termination::read_runtime_termination
    pub async fn runtime_termination(
        &self,
        handle: &RuntimeHandle,
    ) -> Result<Option<RuntimeTermination>> {
        let Some(object) = self.get(handle).await? else {
            return Ok(None);
        };
        let name = object.name_any();
        let uid = object
            .uid()
            .ok_or_else(|| unavailable("Sandbox UID missing"))?;
        cma_sandbox_adapter::termination::read_runtime_termination(&self.pods, &name, |pod| {
            model::owned_pod(pod, &self.config, &name, &uid)
        })
        .await
        .map_err(api_error)
    }

    // formal: blocked — Supply the trusted recovery command and existing runtime authority. | Typed Layer 3 intent, exact binding and Control capacity | The Adapter validates the original command before acquiring the existing permit. | agent_sandbox::runtime_recovery::tests::recovery_command_bounds_input_and_argv_and_refuses_capacity_without_kubernetes_requests
    pub(crate) async fn run_recovery_command(
        &self,
        runtime: &RuntimeHandle,
        command: &RuntimeRecoveryCommand,
    ) -> Result<Vec<u8>> {
        runtime_recovery::run_owned_recovery(
            &self.pods,
            recovery_command(command),
            async {
                Ok::<_, crate::AdapterError>(
                    self.runtime_capacity
                        .acquire_request(super::RuntimeWorkloadClass::Control)
                        .await?,
                )
            },
            || self.pod_binding(runtime),
            || super::parse_handle(runtime),
        )
        .await
    }

    // formal: blocked — Forward the already qualified idle-bootstrap Pod and trusted request. | Adapter Kubernetes exec | Preserve the same fixed command and Pod identity. | agent_sandbox::pool::backend_tests::assignment_cache::nonexecuting::idle_bootstrap::idle_proof_requires_exact_graph_then_inspects_without_assignment_or_write
    pub(super) async fn inspect_pod(
        &self,
        pod_name: &str,
        command: &RuntimeRecoveryCommand,
    ) -> Result<Vec<u8>> {
        runtime_recovery::inspect_pod(&self.pods, pod_name, recovery_command(command))
            .await
            .map_err(Into::into)
    }
}

// formal: no decision — Borrow all original command fields for the provider call.
fn recovery_command(command: &RuntimeRecoveryCommand) -> RecoveryCommand<'_> {
    RecoveryCommand {
        program: &command.program,
        args: &command.args,
        input: &command.input,
    }
}

impl From<RecoveryError> for crate::AdapterError {
    // formal: blocked — Keep the original recovery error category and public diagnostic. | Kube and foreign error mapping | Delegate provider errors to the original mapper and preserve fixed local messages. | agent_sandbox::runtime_recovery::tests::recovery_command_rejects_exit_output_and_identity_failures_without_private_diagnostics
    fn from(error: RecoveryError) -> Self {
        match error {
            RecoveryError::Provider(error) => api_error(error),
            RecoveryError::Rejected(detail) => rejected(detail),
            RecoveryError::Unavailable(detail) => unavailable(detail),
        }
    }
}

#[cfg(test)]
#[path = "runtime_recovery_tests.rs"]
mod tests;

#[cfg(test)]
use crate::AdapterError;
#[cfg(test)]
use cma_sandbox_adapter::runtime_recovery::{IO_LIMIT, RECOVERY_TIMEOUT};
#[cfg(test)]
use cma_sandbox_adapter::runtime_recovery_policy::ARGUMENT_LIMIT;
#[cfg(test)]
use std::time::Duration;

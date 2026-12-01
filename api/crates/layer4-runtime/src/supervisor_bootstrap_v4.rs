use std::time::Instant;

use layer3_adapter::wire::v4::{
    BootstrapRuntimePayload, BootstrapRuntimeReceipt, CommandPlan, CredentialPlan,
    InitializeWorkspacePayload,
};
use layer3_adapter::{CredentialFrame, InstallRequest};

use super::{Phase, Supervisor};
use crate::failure::{Result, RuntimeError};
use crate::mutation_ledger::{Fenced, MutationPermit};

impl Supervisor {
    pub(crate) async fn bootstrap_runtime_effect(
        &self,
        permit: &MutationPermit,
        started: bool,
        request: BootstrapRuntimePayload,
    ) -> Fenced<BootstrapRuntimeReceipt> {
        self.require_bootstrap_binding()?;
        let BootstrapRuntimePayload {
            rt_op_id,
            credential,
            install,
            default_workspace,
        } = request;
        let workspace = InitializeWorkspacePayload {
            rt_op_id: rt_op_id.clone(),
            workspace: default_workspace,
            setup: CommandPlan {
                commands: Vec::new(),
                timeout_seconds: install.timeout_seconds,
                total_timeout_seconds: install.total_timeout_seconds,
                output_limit_bytes: install.output_limit_bytes,
            },
        };
        crate::workspace_source::staging::validate(&workspace)?;

        let frame = self
            .validate_bootstrap_credential(&rt_op_id, credential)
            .await?;
        let ledger = self.mutations.mutation_ledger()?;
        if let Err(refusal) = ledger.publish_mutation(permit, || Ok(())).await? {
            return Ok(Err(refusal));
        }
        let install = InstallRequest::with_timeouts(
            &rt_op_id,
            install.commands,
            install.timeout_seconds,
            install.total_timeout_seconds,
            install.output_limit_bytes,
        );
        let since = Instant::now();
        let outcome = crate::install::run(&self.config, &install).await;
        tracing::info!(
            event = "bootstrap_phase",
            phase = "install",
            boot = self.boot_id(),
            operation = rt_op_id,
            fence = permit.accepted_fence(),
            outcome = outcome
                .as_ref()
                .map_or_else(|error| error.code.as_str(), |_| "completed"),
            elapsed_ms = since.elapsed().as_millis() as u64,
            "runtime bootstrap installation settled"
        );
        let installed = outcome?;
        if let Err(refusal) = ledger.publish_mutation(permit, || Ok(())).await? {
            return Ok(Err(refusal));
        }
        {
            let mut phase = self.phase.write().await;
            if *phase == Phase::Provisioned {
                *phase = Phase::Installed;
            }
        }
        self.activate_bootstrap_credential(&frame).await?;
        let published = match self
            .initialize_workspace_effect(permit, started, workspace)
            .await?
        {
            Ok(receipt) => receipt.workspace,
            Err(refusal) => return Ok(Err(refusal)),
        };
        Ok(Ok(BootstrapRuntimeReceipt {
            rt_op_id,
            default_workspace: published,
            install_commands: installed.commands,
        }))
    }

    pub(super) fn require_bootstrap_binding(&self) -> Result<crate::persistent_home::Binding> {
        crate::persistent_home::verify(&self.config)?.ok_or_else(|| {
            RuntimeError::rejected(
                "persistent_home_invalid",
                "runtime bootstrap requires a bound persistent home",
            )
        })
    }

    pub(super) async fn validate_bootstrap_credential(
        &self,
        operation: &str,
        credential: CredentialPlan,
    ) -> Result<CredentialFrame> {
        let frame = CredentialFrame {
            operation_id: operation.to_owned(),
            value: credential.value,
            custody_generation: credential.custody_generation,
            github_route: credential.github_route,
        };
        if frame.github_route.is_some() && !self.supports_exact_github_credential_route() {
            return Err(RuntimeError::rejected(
                "credential_github_route_unavailable",
                "runtime does not have a GitHub credential proxy",
            ));
        }
        // Validate using private custody with no listeners. Installation must
        // finish before the credential becomes visible to any runtime proxy.
        crate::upstream::CredentialHolder::new()
            .install(&frame)
            .await?;
        Ok(frame)
    }

    pub(super) async fn activate_bootstrap_credential(
        &self,
        frame: &CredentialFrame,
    ) -> Result<()> {
        let since = Instant::now();
        let result = self.install_credential(frame).await;
        tracing::info!(
            event = "bootstrap_phase",
            phase = "credential_activation",
            boot = self.boot_id(),
            operation = frame.operation_id,
            outcome = result
                .as_ref()
                .map_or_else(|error| error.code.as_str(), |_| "completed"),
            elapsed_ms = since.elapsed().as_millis() as u64,
            "runtime credential activation settled"
        );
        result?;
        tracing::info!(
            event = "bootstrap_phase",
            phase = "proxy_available",
            boot = self.boot_id(),
            operation = frame.operation_id,
            "runtime credential proxies activated"
        );
        Ok(())
    }
}

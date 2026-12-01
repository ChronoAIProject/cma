//! Deliver pending credentials under independent custody of the active runtime.

use super::{support::material_matches, SandboxWorker};
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use layer2_core::DeterministicKeyTree;
use layer3_adapter::wire::v4::{CredentialPlan, RotateCredentialPayload, RuntimeIdentity};
use layer3_adapter::wire::FencedRequest;
use layer3_adapter::{RuntimeCredential, RuntimeHandle};
use std::time::{Duration, SystemTime};

/// E5 confirms the selected member at this exact, running receiver.
pub(crate) struct CredentialReceiverProof {
    pub(crate) runtime: RuntimeIdentity,
    pub(crate) owner_epoch: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct CredentialMaintenanceGrant {
    pub(crate) member: String,
    pub(crate) owner_epoch: i64,
    pub(crate) generation: i64,
    pub(crate) boot_id: String,
    pub(crate) write_fence: i64,
    pub(crate) lease_until_ms: i64,
}

impl SandboxWorker {
    pub(super) async fn deliver_pending_credential(
        &self,
        store: &MongoSandboxStore,
        sandbox: &Sandbox,
        confirmed: CredentialReceiverProof,
        placement_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<bool, SandboxStoreError> {
        let (Some(binding), Some(pending), Some(lease)) = (
            sandbox.runtime.as_ref(),
            sandbox.credential.pending.as_ref(),
            sandbox.operation_lease(),
        ) else {
            return Ok(false);
        };
        let runtime = confirmed.runtime;
        if sandbox.credential.source.is_managed()
            || runtime.sandbox_id != sandbox.id.as_str()
            || binding.provision_generation != Some(runtime.generation)
            || binding.boot_id.as_deref() != Some(runtime.boot_id.as_str())
        {
            return Ok(false);
        }
        let phases = store.sandbox_phases("active");
        let now_ms = phases.server_time_ms().await?;
        let grant = CredentialMaintenanceGrant {
            member: self.config.holder.clone(),
            generation: i64::try_from(runtime.generation).map_err(unavailable)?,
            owner_epoch: i64::try_from(confirmed.owner_epoch).map_err(unavailable)?,
            boot_id: runtime.boot_id.clone(),
            write_fence: i64::try_from(lease.op_fence).map_err(unavailable)?,
            lease_until_ms: now_ms.saturating_add(15_000),
        };
        if !store.claim_credential_maintenance(sandbox, &grant).await? || !placement_current() {
            return Ok(false);
        }
        let remaining = grant
            .lease_until_ms
            .saturating_sub(phases.server_time_ms().await?);
        let duration = Duration::from_millis(u64::try_from(remaining).unwrap_or(0));
        let work = async {
            let material = self
                .dependencies
                .credentials
                .material(&sandbox.id, pending.generation)
                .await
                .map_err(unavailable)?
                .filter(|material| material_matches(sandbox, pending, material))
                .ok_or(SandboxStoreError::Conflict)?;
            if !placement_current() {
                return Ok(false);
            }
            let keys = DeterministicKeyTree::new(
                sandbox.id.as_str(),
                format!("credential-maintenance:{}", pending.generation),
                lease.op_fence,
            );
            let action = keys
                .supervisor_operation_key("rotate_credential")
                .to_string();
            let request = FencedRequest::new_v4(
                lease.op_fence,
                RotateCredentialPayload {
                    rt_op_id: action.clone(),
                    credential: CredentialPlan {
                        value: RuntimeCredential::new(material.value.expose()),
                        custody_generation: Some(pending.generation),
                        github_route: material.github_route,
                    },
                },
                layer3_adapter::wire::v4::MutationProvenance {
                    originating_fence: lease.op_fence,
                    runtime,
                    workspace_id: None,
                },
            );
            let receipt = self
                .dependencies
                .adapter
                .rotate_credential(&RuntimeHandle::new(&binding.runtime_id), &request)
                .await
                .map_err(unavailable)?;
            if receipt.authority_fence != lease.op_fence
                || receipt.receipt.rt_op_id != action
                || !receipt.receipt.installed
            {
                return Err(SandboxStoreError::Conflict);
            }
            if !placement_current() {
                return Ok(false);
            }
            let at_ms = phases.server_time_ms().await?;
            let at = SystemTime::UNIX_EPOCH
                .checked_add(Duration::from_millis(
                    u64::try_from(at_ms).map_err(unavailable)?,
                ))
                .ok_or(SandboxStoreError::Conflict)?;
            store
                .commit_credential_maintenance(
                    sandbox,
                    &grant,
                    pending,
                    layer2_core::rfc3339_at(at),
                )
                .await
        };
        match tokio::time::timeout(duration, work).await {
            Ok(result) => result,
            Err(_) => Ok(false),
        }
    }
}

fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

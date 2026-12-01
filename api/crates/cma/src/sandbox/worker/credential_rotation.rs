//! Deliver pending credentials under independent custody of the active runtime.

use super::{
    fenced_timeout::OperationContext,
    support::{credential_rotation_at, material_matches},
    SandboxWorker,
};
use crate::sandbox::ManagedSandboxCredentials;
use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use layer2_core::DeterministicKeyTree;
use layer3_adapter::wire::v4::{CredentialPlan, RotateCredentialPayload, RuntimeIdentity};
use layer3_adapter::wire::FencedRequest;
use layer3_adapter::{RuntimeCredential, RuntimeHandle};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// A retained receiver predating major-operation leases starts at the same
/// wire fence as the first admitted major operation. Mongo binds its exact
/// absent lease, positive receiver epoch and independent maintenance grant.
pub(crate) const HISTORICAL_CREDENTIAL_WIRE_FENCE: u64 = 1;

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

#[derive(Clone, Copy)]
pub(crate) enum CredentialIssuanceFence<'a> {
    Revive(&'a OperationContext),
    Active(&'a CredentialMaintenanceGrant),
}

pub(super) struct ManagedMaintenance {
    credentials: Arc<ManagedSandboxCredentials>,
    custody: Arc<MongoSandboxCredentialStore>,
}

impl CredentialMaintenanceGrant {
    pub(crate) fn effect_keys(
        &self,
        sandbox: &Sandbox,
        generation: u64,
    ) -> Result<DeterministicKeyTree, SandboxStoreError> {
        let fence = u64::try_from(self.write_fence).map_err(unavailable)?;
        Ok(DeterministicKeyTree::new(
            sandbox.id.as_str(),
            format!("credential-maintenance:{generation}"),
            fence,
        ))
    }
}

impl SandboxWorker {
    pub(crate) fn install_managed_credential_maintenance(
        &self,
        credentials: Arc<ManagedSandboxCredentials>,
        custody: Arc<MongoSandboxCredentialStore>,
    ) -> Result<(), SandboxStoreError> {
        self.managed_maintenance
            .set(ManagedMaintenance {
                credentials,
                custody,
            })
            .map_err(|_| {
                SandboxStoreError::InvalidTransaction(
                    "managed credential maintenance is already registered",
                )
            })
    }

    pub(super) async fn maintain_active_credential(
        &self,
        store: &MongoSandboxStore,
        sandbox: &Sandbox,
        confirmed: CredentialReceiverProof,
        member: &str,
        placement_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<bool, SandboxStoreError> {
        let Some(binding) = sandbox.runtime.as_ref() else {
            return Ok(false);
        };
        let write_fence = sandbox
            .operation_lease()
            .map_or(HISTORICAL_CREDENTIAL_WIRE_FENCE, |lease| lease.op_fence);
        let runtime = confirmed.runtime;
        if runtime.sandbox_id != sandbox.id.as_str()
            || binding.provision_generation != Some(runtime.generation)
            || binding.boot_id.as_deref() != Some(runtime.boot_id.as_str())
        {
            return Ok(false);
        }
        let phases = store.sandbox_phases("active");
        let now_ms = phases.server_time_ms().await?;
        let now = system_time(now_ms)?;
        let managed = sandbox.credential.source.is_managed();
        let cleanup = sandbox.credential.revoke_debt.first().filter(|_| managed);
        let pending = sandbox.credential.pending.as_ref();
        let issue = managed
            && pending.is_none()
            && (sandbox.needs_service_access_credential()
                || sandbox.credential.current.is_none()
                || credential_rotation_at(sandbox).is_some_and(|due| due <= now));
        if pending.is_none() && cleanup.is_none() && !issue {
            return Ok(false);
        }
        let grant = CredentialMaintenanceGrant {
            member: member.to_owned(),
            generation: i64::try_from(runtime.generation).map_err(unavailable)?,
            owner_epoch: i64::try_from(confirmed.owner_epoch).map_err(unavailable)?,
            boot_id: runtime.boot_id.clone(),
            write_fence: i64::try_from(write_fence).map_err(unavailable)?,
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
            if let Some(cleanup) = cleanup {
                self.dependencies
                    .credentials
                    .revoke(sandbox, &cleanup.provider_key_id)
                    .await
                    .map_err(unavailable)?;
                if !placement_current() {
                    return Ok(false);
                }
                let at = layer2_core::rfc3339_at(system_time(phases.server_time_ms().await?)?);
                return store
                    .complete_managed_credential_cleanup(
                        sandbox,
                        &grant,
                        &cleanup.provider_key_id,
                        at,
                    )
                    .await;
            }
            if issue {
                let issuer =
                    self.managed_maintenance
                        .get()
                        .ok_or(SandboxStoreError::InvalidTransaction(
                            "managed credential maintenance is unregistered",
                        ))?;
                let material = issuer
                    .credentials
                    .issue_for_maintenance(&issuer.custody, sandbox, &grant, now)
                    .await
                    .map_err(unavailable)?;
                if !placement_current()
                    || !material_matches(sandbox, &material.authority, &material)
                {
                    return Ok(false);
                }
                let at = layer2_core::rfc3339_at(system_time(phases.server_time_ms().await?)?);
                return store
                    .stage_managed_credential(sandbox, &grant, material.authority, at)
                    .await;
            }
            let pending = pending.ok_or(SandboxStoreError::Conflict)?;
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
            let keys = grant.effect_keys(sandbox, pending.generation)?;
            let action = keys
                .supervisor_operation_key("rotate_credential")
                .to_string();
            let request = FencedRequest::new_v4(
                write_fence,
                RotateCredentialPayload {
                    rt_op_id: action.clone(),
                    credential: CredentialPlan {
                        value: RuntimeCredential::new(material.value.expose()),
                        custody_generation: Some(pending.generation),
                        github_route: material.github_route,
                    },
                },
                layer3_adapter::wire::v4::MutationProvenance {
                    originating_fence: write_fence,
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
            if receipt.authority_fence != write_fence
                || receipt.receipt.rt_op_id != action
                || !receipt.receipt.installed
            {
                return Err(SandboxStoreError::Conflict);
            }
            if !placement_current() {
                return Ok(false);
            }
            let at = system_time(phases.server_time_ms().await?)?;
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

fn system_time(ms: i64) -> Result<SystemTime, SandboxStoreError> {
    SystemTime::UNIX_EPOCH
        .checked_add(Duration::from_millis(
            u64::try_from(ms).map_err(unavailable)?,
        ))
        .ok_or(SandboxStoreError::Conflict)
}

fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

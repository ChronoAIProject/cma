//! Deliver pending credentials under independent custody of the active runtime.

use super::{
    fenced_timeout::OperationContext,
    support::{credential_valid_for_delivery, material_matches},
    SandboxWorker,
};
use crate::agent_manager::takeover::ConfirmedSandboxReceiver;
use crate::sandbox::ManagedSandboxCredentials;
use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};
use cma_sandbox_ops::worker::credential_rotation::{
    credential_maintenance_plan, credential_rotation_is_due, matches_displaced_credential,
};
use cma_sandbox_ops::worker::credential_rules::{
    credential_rotation_receipt, credential_rotation_receiver, CredentialMaintenance,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use layer2_core::DeterministicKeyTree;
#[cfg(test)]
use layer3_adapter::wire::v4::MutationProvenance;
use layer3_adapter::wire::v4::{
    CredentialPlan, RotateCredentialRequest, RotateCredentialResponse, RuntimeIdentity,
};
use layer3_adapter::{RuntimeCredential, RuntimeHandle, SandboxAdapter};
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
    /// The acknowledged Sandbox owner the rotation presents. The runtime admits
    /// a Sandbox-owned rotation only from the owner it acknowledged.
    pub(crate) receiver: ConfirmedSandboxReceiver,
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
    Create(&'a OperationContext),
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

pub(crate) use cma_sandbox_ops::worker::credential_rotation::{
    active_rotation_request, credential_delivery_projection, retained_pending_requires_replacement,
};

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
        let CredentialReceiverProof {
            runtime,
            owner_epoch,
            receiver,
        } = confirmed;
        if !credential_rotation_receiver(
            sandbox.id.as_str(),
            (binding.provision_generation, binding.boot_id.as_deref()),
            (&runtime.sandbox_id, runtime.generation, &runtime.boot_id),
        ) {
            return Ok(false);
        }
        let phases = store.sandbox_phases("active");
        let now_ms = phases.server_time_ms().await?;
        let now = system_time(now_ms)?;
        let replace = self.managed_maintenance.get().is_some()
            && retained_pending_requires_replacement(sandbox)?;
        let plan = match credential_maintenance_plan(sandbox, replace) {
            CredentialMaintenance::Idle => return Ok(false),
            CredentialMaintenance::CheckRotation => {
                if !credential_rotation_is_due(sandbox, now) {
                    return Ok(false);
                }
                CredentialMaintenance::Issue(None)
            }
            CredentialMaintenance::Deliver(pending) => {
                if !credential_valid_for_delivery(sandbox, now)
                    || credential_delivery_projection(
                        sandbox,
                        pending,
                        layer2_core::rfc3339_at(now),
                    )?
                    .is_none()
                {
                    return Ok(false);
                }
                CredentialMaintenance::Deliver(pending)
            }
            plan => plan,
        };
        let grant = CredentialMaintenanceGrant {
            member: member.to_owned(),
            generation: i64::try_from(runtime.generation).map_err(unavailable)?,
            owner_epoch: i64::try_from(owner_epoch).map_err(unavailable)?,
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
            if let CredentialMaintenance::Clean(cleanup) = plan {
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
            if let CredentialMaintenance::Issue(displaced) = plan {
                let issuer =
                    self.managed_maintenance
                        .get()
                        .ok_or(SandboxStoreError::InvalidTransaction(
                            "managed credential maintenance is unregistered",
                        ))?;
                if let Some(displaced) = displaced {
                    let retained = self
                        .dependencies
                        .credentials
                        .material(&sandbox.id, displaced.generation)
                        .await
                        .map_err(unavailable)?;
                    if !matches_displaced_credential(sandbox, displaced, retained.as_ref()) {
                        return Ok(false);
                    }
                }
                if !placement_current() {
                    return Ok(false);
                }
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
            let CredentialMaintenance::Deliver(pending) = plan else {
                return Err(SandboxStoreError::Conflict);
            };
            let material = self
                .dependencies
                .credentials
                .material(&sandbox.id, pending.generation)
                .await
                .map_err(unavailable)?
                .filter(|material| material_matches(sandbox, pending, material))
                .ok_or(SandboxStoreError::Conflict)?;
            let now = system_time(phases.server_time_ms().await?)?;
            if !placement_current()
                || !credential_valid_for_delivery(sandbox, now)
                || credential_delivery_projection(sandbox, pending, layer2_core::rfc3339_at(now))?
                    .is_none()
            {
                return Ok(false);
            }
            let request = active_rotation_request(
                sandbox.id.as_str(),
                pending.generation,
                runtime,
                CredentialPlan {
                    value: RuntimeCredential::new(material.value.expose()),
                    custody_generation: Some(pending.generation),
                    github_route: material.github_route,
                },
            )?;
            let Some(receipt) = rotate_as_sandbox_owner(
                self.dependencies.adapter.as_ref(),
                &RuntimeHandle::new(&binding.runtime_id),
                &request,
                &receiver,
            )
            .await
            else {
                return Ok(false);
            };
            let receipt = receipt.map_err(unavailable)?;
            if !credential_rotation_receipt(
                (request.authority_fence, &request.request.rt_op_id),
                (receipt.authority_fence, &receipt.receipt.rt_op_id),
                receipt.receipt.installed,
            ) {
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

/// Send an active rotation as the Sandbox owner the runtime acknowledged,
/// bounded by its receiver lease. An expired acknowledgement, one for another
/// receiver, or a rotation still pending when the lease passes sends nothing
/// further; the delivery is retried under fresh custody.
pub(crate) async fn rotate_as_sandbox_owner(
    adapter: &dyn SandboxAdapter,
    handle: &RuntimeHandle,
    request: &RotateCredentialRequest,
    receiver: &ConfirmedSandboxReceiver,
) -> Option<layer3_adapter::Result<RotateCredentialResponse>> {
    receiver
        .send(handle, adapter.rotate_credential(handle, request))
        .await
}

#[cfg(test)]
#[path = "credential_rotation_tests.rs"]
pub(in crate::sandbox) mod tests;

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

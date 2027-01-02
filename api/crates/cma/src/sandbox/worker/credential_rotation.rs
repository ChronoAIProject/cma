//! Deliver pending credentials under independent custody of the active runtime.

use super::{
    fenced_timeout::OperationContext,
    support::{credential_rotation_at, credential_valid_for_delivery, material_matches},
    SandboxWorker,
};
use crate::agent_manager::takeover::ConfirmedSandboxReceiver;
use crate::sandbox::ManagedSandboxCredentials;
use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxCredentialAuthority, SandboxStatus};
use layer2_core::DeterministicKeyTree;
use layer3_adapter::wire::v4::{
    CredentialPlan, MutationProvenance, RotateCredentialPayload, RotateCredentialRequest,
    RotateCredentialResponse, RuntimeIdentity,
};
use layer3_adapter::wire::FencedRequest;
use layer3_adapter::{RuntimeCredential, RuntimeHandle, SandboxAdapter};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// A retained receiver predating major-operation leases starts at the same
/// wire fence as the first admitted major operation. Mongo binds its exact
/// absent lease, positive receiver epoch and independent maintenance grant.
pub(crate) const HISTORICAL_CREDENTIAL_WIRE_FENCE: u64 = 1;
// Reserve part of the claim for its guarded hold transaction.
const RENEWAL_HOLD_SETTLEMENT_BUDGET: Duration = Duration::from_secs(3);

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

// formal: blocked — Compare a retained pending fingerprint with the current service roster. | cross-crate call | cma-auth proves consent_targets::key_scope. CMA hashes the services before consent substitution. | sandbox::credential::tests::legacy_admission_tests::pending_key_hashes_service_names_before_connection_substitution
pub(crate) fn retained_pending_requires_replacement(
    sandbox: &Sandbox,
) -> Result<bool, SandboxStoreError> {
    let Some(pending) = sandbox.credential.pending.as_ref() else {
        return Ok(false);
    };
    if sandbox.operation_lease().is_some()
        || !sandbox.credential.source.is_managed()
        || sandbox.credential.key_generation != pending.generation
        || sandbox
            .credential
            .current
            .as_ref()
            .is_some_and(|current| current.provider_key_id == pending.provider_key_id)
    {
        return Ok(false);
    }
    let effective_scope = layer2_core::profiles::content_digest(
        &crate::sandbox::credential_key_scope(sandbox).services,
    )
    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok(pending.grant_fingerprint != effective_scope)
}

// formal: blocked — Check the pending key against the current service roster before projecting delivery. | cross-crate call | cma-auth proves consent_targets::key_scope. CMA hashes its service roster for comparison with the pending fingerprint. | sandbox::worker_tests::native_suspension_tests::service_access::hot_scope_keeps_original_native_request_until_explicit_resume_then_pins_new_request
pub(crate) fn credential_delivery_projection(
    sandbox: &Sandbox,
    authority: &SandboxCredentialAuthority,
    at: String,
) -> Result<Option<Sandbox>, SandboxStoreError> {
    let previous = sandbox.credential.current.as_ref();
    if sandbox.status != SandboxStatus::Active
        || sandbox.credential.pending.as_ref() != Some(authority)
        || sandbox.credential.key_generation != authority.generation
        || previous.is_some_and(|key| key.provider_key_id == authority.provider_key_id)
        || at < sandbox.updated_at
    {
        return Ok(None);
    }
    let Some(binding) = sandbox.runtime.as_ref() else {
        return Ok(None);
    };
    let effective_scope = layer2_core::profiles::content_digest(
        &crate::sandbox::credential_key_scope(sandbox).services,
    )
    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    if authority.grant_fingerprint != effective_scope {
        return Ok(None);
    }
    let mut next = sandbox.clone();
    if sandbox.credential.source.is_managed() {
        if let Some(previous) = previous {
            next.credential
                .queue_revoke(previous.provider_key_id.clone(), at.clone());
        }
        next.credential.current = next.credential.pending.take();
        next.credential.delivered = true;
        next.updated_at = at;
        next.revision = next
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        next.validate()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    } else {
        let previous = previous.ok_or(SandboxStoreError::Conflict)?;
        next.complete_live_credential_delivery(binding, authority, at)
            .map_err(|_| SandboxStoreError::Conflict)?;
        next.credential
            .revoke_debt
            .retain(|debt| debt.provider_key_id != previous.provider_key_id);
    }
    Ok(Some(next))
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
        let CredentialReceiverProof {
            runtime,
            owner_epoch,
            receiver,
        } = confirmed;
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
        let pending = sandbox.credential.pending.as_ref();
        let cleanup = sandbox
            .credential
            .revoke_debt
            .first()
            .filter(|_| managed && pending.is_none());
        let replace = self.managed_maintenance.get().is_some()
            && retained_pending_requires_replacement(sandbox)?;
        let issue = replace
            || (managed
                && pending.is_none()
                && cleanup.is_none()
                && (sandbox.needs_service_access_credential()
                    || sandbox.credential.current.is_none()
                    || credential_rotation_at(sandbox).is_some_and(|due| due <= now)));
        if pending.is_none() && cleanup.is_none() && !issue {
            return Ok(false);
        }
        if let Some(pending) = pending.filter(|_| !replace) {
            if !credential_valid_for_delivery(sandbox, now)
                || credential_delivery_projection(sandbox, pending, layer2_core::rfc3339_at(now))?
                    .is_none()
            {
                return Ok(false);
            }
        }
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
        let prepare_by =
            tokio::time::Instant::now() + duration.saturating_sub(RENEWAL_HOLD_SETTLEMENT_BUDGET);
        let work = async {
            if let Some(cleanup) = cleanup {
                let result = match self.managed_maintenance.get() {
                    Some(issuer) => {
                        use crate::sandbox::legacy_credentials::SandboxCredentialProvenance;
                        store
                            .require_ordinary(&sandbox.id)
                            .await
                            .map_err(unavailable)?;
                        issuer
                            .credentials
                            .revoke_for_maintenance(sandbox, cleanup, prepare_by, placement_current)
                            .await
                    }
                    None => {
                        self.dependencies
                            .credentials
                            .revoke(sandbox, &cleanup.provider_key_id)
                            .await
                    }
                };
                if let Err(error) = result {
                    return self
                        .defer_credential_renewal(store, sandbox, &grant, error, placement_current)
                        .await;
                }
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
                if let Some(displaced) = pending {
                    let retained = self
                        .dependencies
                        .credentials
                        .material(&sandbox.id, displaced.generation)
                        .await
                        .map_err(unavailable)?;
                    if retained.as_ref().is_none_or(|material| {
                        material.owner != sandbox.owner
                            || material.sandbox_id != sandbox.id
                            || material.source != sandbox.credential.source
                            || &material.authority != displaced
                    }) {
                        return Ok(false);
                    }
                }
                if !placement_current() {
                    return Ok(false);
                }
                let material = match issuer
                    .credentials
                    .issue_for_maintenance(&issuer.custody, sandbox, &grant, now, prepare_by)
                    .await
                {
                    Ok(material) => material,
                    Err(error) => {
                        return self
                            .defer_credential_renewal(
                                store,
                                sandbox,
                                &grant,
                                error,
                                placement_current,
                            )
                            .await
                    }
                };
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
            if receipt.authority_fence != request.authority_fence
                || receipt.receipt.rt_op_id != request.request.rt_op_id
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
    async fn defer_credential_renewal(
        &self,
        store: &MongoSandboxStore,
        sandbox: &Sandbox,
        grant: &CredentialMaintenanceGrant,
        error: crate::sandbox::CredentialError,
        placement_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<bool, SandboxStoreError> {
        use crate::sandbox::CredentialError;
        let notice = match error {
            CredentialError::RenewalApprovalRequired | CredentialError::ServiceNotGranted(_) => {
                true
            }
            CredentialError::RenewalAuthorityUnavailable => false,
            error => return Err(unavailable(error)),
        };
        if placement_current() {
            store
                .defer_credential_renewal(sandbox, grant, notice)
                .await?;
        }
        Ok(false)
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

/// Active maintenance does not advance the major-operation fence, so the
/// runtime's credential scope is fenced by the custody generation instead.
/// Each delivery generation therefore has its own fence, origin and key.
pub(crate) fn active_rotation_request(
    sandbox_id: &str,
    generation: u64,
    runtime: RuntimeIdentity,
    credential: CredentialPlan,
) -> Result<RotateCredentialRequest, SandboxStoreError> {
    if generation == 0 {
        return Err(SandboxStoreError::Conflict);
    }
    let action = DeterministicKeyTree::new(
        sandbox_id,
        format!("credential-maintenance:{generation}"),
        generation,
    )
    .supervisor_operation_key("rotate_credential")
    .to_string();
    Ok(FencedRequest::new_v4(
        generation,
        RotateCredentialPayload {
            rt_op_id: action,
            credential,
        },
        MutationProvenance {
            originating_fence: generation,
            runtime,
            workspace_id: None,
        },
    ))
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

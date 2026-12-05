use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::{Sandbox, SandboxStatus, SandboxStoreError};
use mongodb::bson::{self, Bson, Document};

use super::adapter_contract::DetachedHomeAuthority;

pub(crate) const DETACHED_AUTHORITY: &str = "warm_pool_v2_detached_authority";
pub(crate) const V2_CLAIM_GUARD: &str = "warm_pool_v2_claim_guard";

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2ClaimGuardRecord {
    pub debt_key: String,
    pub claim_key: String,
    pub claim_name: String,
    pub pool_id: String,
    pub op_id: String,
    pub origin_fence: u64,
    pub runtime_generation: u64,
}

pub(crate) fn validate_row(row: &Document, sandbox: &Sandbox) -> Result<(), SandboxStoreError> {
    let home = sandbox.lifecycle.home.as_deref();
    let detached_receipt = home.is_some_and(|home| {
        home.native_pool.is_none()
            && home
                .receipt
                .as_ref()
                .is_some_and(|receipt| receipt.native_authority.is_some())
    });
    let marker = match row.get(DETACHED_AUTHORITY) {
        Some(Bson::Document(marker)) => marker,
        None if !detached_receipt => return Ok(()),
        _ => return Err(invalid()),
    };
    let authority: DetachedHomeAuthority =
        bson::deserialize_from_document(marker.clone()).map_err(|_| invalid())?;
    let attachment = &authority.home_attachment;
    let receipt = &authority.home_receipt;
    let origin = receipt.native_authority.as_deref().ok_or_else(invalid)?;
    let claim = &origin.claim;
    if attachment.validate_for(sandbox.id.as_str()).is_err()
        || &attachment.receipt != receipt
        || claim.request.validate().is_err()
        || claim.name.is_empty()
        || claim.uid.is_empty()
        || claim.resource_version.is_empty()
        || origin.sandbox_uid.is_empty()
        || authority.claim_name != claim.name
        || authority.claim_uid != claim.uid
        || claim.sandbox_name.as_deref() != Some(authority.sandbox_name.as_str())
        || authority.sandbox_uid != origin.sandbox_uid
        || authority.pvc_name != receipt.storage_reference
        || authority.pvc_uid != origin.pvc_uid
        || authority.pool_id != claim.request.pool.config_sha256
        || authority.image != claim.request.pool.spec.image.uri
    {
        return Err(invalid());
    }
    if !detached_receipt {
        // Adoption writes its authority before Create attaches the Home.
        let awaiting_attachment = sandbox.status == SandboxStatus::Provisioning
            && sandbox.runtime.is_none()
            && home.is_none_or(|home| {
                !home.released
                    && home.native_pool.is_none()
                    && home.receipt.is_none()
                    && home.request == attachment.request
            })
            && sandbox
                .operation_lease()
                .is_some_and(|lease| lease.op_kind == MajorOpKind::ProvisionSandbox);
        return if awaiting_attachment {
            Ok(())
        } else {
            Err(invalid())
        };
    }
    let home = home.ok_or_else(invalid)?;
    if home.request != attachment.request || home.receipt.as_ref() != Some(receipt) {
        return Err(invalid());
    }
    let runtime_id = format!(
        "agent-sandbox:{}:{}",
        authority.sandbox_name, origin.sandbox_uid
    );
    for binding in sandbox
        .runtime
        .iter()
        .chain(sandbox.lifecycle.suspended_runtime.as_deref())
    {
        if binding.runtime_id != runtime_id
            || !binding.valid_boot_id()
            || binding.provision_generation.is_none_or(|generation| {
                generation < claim.request.runtime_generation
                    || (generation == claim.request.runtime_generation
                        && binding.runtime_version != authority.image)
            })
        {
            return Err(invalid());
        }
    }
    Ok(())
}

fn invalid() -> SandboxStoreError {
    SandboxStoreError::Corrupt("detached Home authority disagrees with its Sandbox".into())
}

#[cfg(test)]
mod tests;

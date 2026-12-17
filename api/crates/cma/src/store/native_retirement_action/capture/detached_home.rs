use super::super::transaction::{child_error, positive_integer, AdoptedPoolClaim};
use super::*;
use crate::store::warm_pools_v2::{
    adapter_contract::DetachedHomeAuthority, layer3_bridge::normalize_k8s_claim_name,
};
use layer2_core::{sandbox::SandboxHome, DeterministicKeyTree};
use layer3_adapter::HomeVolumeReceipt;

pub(super) const DETACHED_AUTHORITY: &str = "warm_pool_v2_detached_authority";
pub(super) const ALLOCATION_DISPATCH: &str = "op_create_allocation_dispatch";

/// Recover the original Home during the interval after adoption and before
/// Create publishes its receipt. The retirement seal already fenced Create.
pub(super) fn unpublished(
    parent: &Document,
    sandbox: &Sandbox,
    claim: Option<&AdoptedPoolClaim>,
) -> Result<Option<SandboxHome>, RetirementApplyError> {
    let Some(claim) = claim else {
        return if parent.contains_key(DETACHED_AUTHORITY) {
            Err(invalid_authority())
        } else {
            Ok(None)
        };
    };
    let marker = parent
        .get_document(ALLOCATION_DISPATCH)
        .map_err(child_error)?;
    let generation = positive_integer(marker, "runtime_generation")?;
    if marker.get_str("op_id").ok() != Some(claim.op_id.as_str())
        || positive_integer(marker, "origin_fence")? != claim.fence
        || marker.get_str("allocation_id").ok()
            != Some(DeterministicKeyTree::runtime_allocation_name(sandbox.id.as_str()).as_str())
    {
        return Err(invalid_authority());
    }

    let claim_name = normalize_k8s_claim_name(&claim.payload.claim_name);
    let mut published = None;
    for home in sandbox.lifecycle.home.iter().map(Box::as_ref).chain(
        sandbox
            .lifecycle
            .superseded_homes
            .iter()
            .map(|entry| entry.home.as_ref()),
    ) {
        let Some(receipt) = &home.receipt else {
            continue;
        };
        let Some(origin) = &receipt.native_authority else {
            continue;
        };
        if origin.claim.name != claim_name {
            continue;
        }
        home.validate(&sandbox.id).map_err(child_error)?;
        validate_receipt(receipt, claim, &claim_name, generation)?;
        if published.replace(home).is_some() {
            return Err(invalid_authority());
        }
    }

    let Some(value) = parent.get(DETACHED_AUTHORITY) else {
        return if published.is_some() {
            Ok(None)
        } else {
            Err(invalid_authority())
        };
    };
    let detached: DetachedHomeAuthority =
        bson::deserialize_from_bson(value.clone()).map_err(child_error)?;
    let receipt = &detached.home_receipt;
    let origin = validate_receipt(receipt, claim, &claim_name, generation)?;
    detached
        .home_attachment
        .validate_for(sandbox.id.as_str())
        .map_err(child_error)?;
    if detached.home_attachment.receipt != *receipt
        || detached.claim_name != origin.claim.name
        || detached.claim_uid != origin.claim.uid
        || origin.claim.sandbox_name.as_deref() != Some(detached.sandbox_name.as_str())
        || detached.sandbox_uid != origin.sandbox_uid
        || detached.pvc_name != receipt.storage_reference
        || detached.pvc_uid != origin.pvc_uid
        || detached.pool_id != claim.payload.pool_id
        || detached.image != origin.claim.request.pool.spec.image.uri
    {
        return Err(invalid_authority());
    }
    if let Some(published) = published {
        if published.request != detached.home_attachment.request
            || published.receipt.as_ref() != Some(receipt)
        {
            return Err(invalid_authority());
        }
        return Ok(None);
    }
    // An unrelated Home must not replace the adopted allocation's custody.
    if sandbox.lifecycle.home.as_deref().is_some_and(|home| {
        home.request != detached.home_attachment.request || home.receipt.is_some()
    }) {
        return Err(invalid_authority());
    }
    Ok(Some(SandboxHome {
        request: detached.home_attachment.request,
        receipt: Some(detached.home_receipt),
        released: false,
        native_pool: None,
    }))
}

fn validate_receipt<'a>(
    receipt: &'a HomeVolumeReceipt,
    claim: &AdoptedPoolClaim,
    claim_name: &str,
    generation: u64,
) -> Result<&'a layer3_adapter::agent_sandbox::NativePoolHomeOrigin, RetirementApplyError> {
    let origin = receipt
        .native_authority
        .as_deref()
        .ok_or_else(invalid_authority)?;
    if origin.claim.name != claim_name
        || origin.claim.request.runtime_generation != generation
        || origin.claim.request.pool.config_sha256 != claim.payload.pool_id
        || origin.claim.request.validate().is_err()
        || origin
            .claim
            .sandbox_name
            .as_deref()
            .is_none_or(str::is_empty)
        || claim
            .payload
            .last_known_sandbox_name
            .as_ref()
            .is_some_and(|name| Some(name) != origin.claim.sandbox_name.as_ref())
    {
        return Err(invalid_authority());
    }
    Ok(origin)
}

fn invalid_authority() -> RetirementApplyError {
    invalid("retirement cannot account for the adopted pool Home")
}

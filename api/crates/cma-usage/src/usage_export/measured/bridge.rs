//! Custody and interval preparation for retained measured binding proofs.

use super::{
    keys,
    preparation::incarnation,
    records::{document, BindingProof},
    MeasuredFormatError,
};
use crate::{
    sandbox_metrics::{Binding, BindingKind},
    usage_export::{
        measured_bridge_rules::{
            bridge_parent_allows, bridge_resource_scope, bridge_start, BridgeBinding, BridgeParent,
            PreviousBridge,
        },
        measured_preparation_rules::incarnation_matches,
        records::ResourceSnapshot,
    },
};
use mongodb::bson::Document;

// formal: core — Project the binding and parent resource into bridge_parent_allows. | measured_usage::measured_bridge_admits_only_the_bound_parent
pub fn bridge_binds_parent(
    binding: &Binding,
    sandbox: &str,
    owner: &str,
    resource: &ResourceSnapshot,
) -> bool {
    bridge_parent_allows(
        BridgeParent {
            sandbox,
            owner,
            home_generation: resource.home_generation.as_deref(),
            runtime_generation: resource.runtime_generation,
        },
        BridgeBinding {
            sandbox: &binding.sandbox_id,
            owner: &binding.owner_subject,
            volume_uid: &binding.volume_uid,
            runtime_generation: binding.runtime_generation,
            compute: binding.kind == BindingKind::Compute,
        },
    )
}

pub struct BridgeWrite {
    pub id: Document,
    pub row: Document,
}

// formal: blocked — Binding contains floating point, physical keys require String formatting and BSON encodes the write. bridge_start, bridge_resource_scope and incarnation_matches prove the interval and resource decisions. | measured_usage::measured_bridge_preserves_gap_and_generation
pub fn prepare_bridge_write(
    binding: &Binding,
    resource: ResourceSnapshot,
    at: u64,
    previous: Option<&BindingProof>,
) -> Result<BridgeWrite, MeasuredFormatError> {
    let from = if let Some(old) = previous {
        let compute = binding.kind == BindingKind::Compute;
        let same_home = incarnation_matches(
            incarnation(&old.resource, BindingKind::Home),
            incarnation(&resource, BindingKind::Home),
        );
        let same_runtime = !compute
            || incarnation_matches(
                incarnation(&old.resource, BindingKind::Compute),
                incarnation(&resource, BindingKind::Compute),
            );
        bridge_start(
            Some(PreviousBridge {
                from: old.verified_from,
                until: old.verified_until,
                owner: &old.binding.owner_subject,
                physical: &old.binding.physical_key(),
                same_resource: bridge_resource_scope(compute, same_home, same_runtime),
            }),
            at,
            &binding.physical_key(),
            &binding.owner_subject,
        )
        .map_err(|_| MeasuredFormatError::Corrupt)?
    } else {
        bridge_start(None, at, "", "").map_err(|_| MeasuredFormatError::Corrupt)?
    };
    let proof = BindingProof {
        binding: binding.clone(),
        resource,
        verified_from: from,
        verified_until: at,
    };
    let prefix = keys::bridge(&binding.id);
    let key = format!("{prefix}{from:016x}");
    Ok(BridgeWrite {
        id: keys::id(&key),
        row: document(&key, &proof)?,
    })
}

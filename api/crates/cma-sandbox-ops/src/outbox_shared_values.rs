//! Use the shared Sandbox debt evidence in the outbox.

pub use cma_sandbox_domain::outbox_debt::{
    CredentialTarget, DebtRef, DebtResource, DispatchReservation, ExpectedDebtGroup,
    ExpectedDebtGroups, GuardOutcome, GuardRef, InsertOutcome, Origin, OwnerSlotReleaseOrigin,
    PoolClaimCleanupPayload, PoolClaimSettlement, PreparedMintIdentity, RetireCredentialGroup,
    RetirementNoEffectProof, SettlementGate, UnbindTarget, WriteDisposition,
};

use cma_types::{sandbox_shard_id, DeterministicKeyTree};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_shared_values_spec.rs");

// Rule — Select the identifier and durable tag of the original compensation resource.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures debt_resource_text_rule(resource, result)))]
pub fn debt_resource_text(resource: &DebtResource) -> (&str, &'static str) {
    match resource {
        DebtResource::Sandbox(id) => (id.as_str(), "sandbox"),
        DebtResource::Workspace(id) => (id.as_str(), "workspace"),
        DebtResource::Agent(id) => (id.as_str(), "agent"),
    }
}

// formal: blocked — Feed the exact resource from debt_resource_text and the immutable operation fence to the existing deterministic key constructor. | outbox_shared_values::outbox_shared_values_preserve_builders
pub fn outbox_origin_key_tree(origin: &Origin) -> DeterministicKeyTree {
    DeterministicKeyTree::new(
        debt_resource_text(&origin.resource).0,
        origin.op_id.as_str(),
        origin.op_fence,
    )
}

// formal: blocked — Apply the existing compensation key framing to the original key tree. | outbox_shared_values::outbox_shared_values_preserve_builders
pub fn outbox_origin_debt_key(origin: &Origin, kind: cma_types::CompensationDebtKind) -> String {
    outbox_origin_key_tree(origin).compensation_debt_key(kind)
}

// formal: blocked — Use the original Sandbox's existing deterministic shard mapping. | outbox_shared_values::outbox_shared_values_preserve_builders
pub fn outbox_origin_shard(origin: &Origin) -> u16 {
    sandbox_shard_id(origin.sandbox_id.as_str())
}

// formal: blocked — Frame the Home debt with the original retirement Sandbox, operation and admission fence. | SHA-256 deterministic key constructor | Use the same outbox_origin_debt_key on the original retirement origin. | outbox_shared_values::outbox_shared_values_preserve_builders
pub fn retirement_home_release_key(
    receipt: &cma_sandbox_domain::retirement_seal::RetirementReceipt,
) -> String {
    let origin = Origin {
        resource: DebtResource::Sandbox(receipt.sandbox_id.clone()),
        sandbox_id: receipt.sandbox_id.clone(),
        owner_id: receipt.owner.clone(),
        op_id: receipt.op_id.clone(),
        op_fence: receipt.op_fence,
        write_fence: receipt.op_fence,
    };
    outbox_origin_debt_key(&origin, cma_types::CompensationDebtKind::HomeStorageRelease)
}

// Rule — Retirement closes only when neither missing evidence nor unresolved debt remains.
#[cfg_attr(verus_keep_ghost, verus_spec(closed => ensures outbox_settlement_closed_rule(gate, closed)))]
pub fn outbox_settlement_closed(gate: &SettlementGate) -> bool {
    gate.missing.is_empty() && gate.unresolved.is_empty()
}

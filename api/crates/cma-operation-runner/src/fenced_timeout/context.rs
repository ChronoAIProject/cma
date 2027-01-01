//! Exact custody and target records shared by the runner and its stores.

use cma_sandbox_domain::lease::ActiveOpLease;
use cma_types::operation_keys::{DerivedOpKey, DeterministicKeyTree};
use cma_types::SandboxId;
use serde::{Deserialize, Serialize};

use super::RollbackResource;
use crate::receiver::{
    receiver_operation_renews, ReceiverClaim, ReceiverIdentity, ReceiverQuiescence,
    ReceiverResource,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("context_spec.rs");

/// Resource named by one numbered operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OperationResource {
    Sandbox,
    /// Reserved for the shared RemoveWorkspace dispatcher.
    #[non_exhaustive]
    Workspace {
        id: String,
    },
    Agent(String),
}

/// The lease, resource and pinned target observed for one operation attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationContext {
    pub sandbox_id: SandboxId,
    pub resource: OperationResource,
    pub lease: ActiveOpLease,
    pub owner_epoch: u64,
    pub runtime_generation: u64,
    pub attempt: u32,
    pub quiescence_target: QuiescenceTarget,
}

impl OperationContext {
    /// Check the persisted renewal against the complete preceding claim.
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures context_renews_result(self, earlier, result),
    ))]
    pub fn renews_receiver_operation(&self, earlier: &Self) -> bool {
        receiver_operation_renews(self.receiver_claim(), earlier.receiver_claim())
    }

    /// Borrow the exact resource and target for the receiver custody check.
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures receiver_projection(self, result),
    ))]
    pub fn receiver_claim(&self) -> ReceiverClaim<'_> {
        let resource = match &self.resource {
            OperationResource::Sandbox => ReceiverResource::Sandbox,
            OperationResource::Workspace { id } => ReceiverResource::Workspace(id.as_str()),
            OperationResource::Agent(id) => ReceiverResource::Agent(id.as_str()),
        };
        let target = match &self.quiescence_target {
            QuiescenceTarget::Allocation {
                allocation_id,
                claim,
                controller,
            } => ReceiverQuiescence::Allocation {
                id: allocation_id.as_str(),
                claim: projected_provider_object(claim),
                controller: projected_provider_object(controller),
            },
            QuiescenceTarget::AgentSlot {
                runtime_id,
                boot_id,
                slot,
                authority_fence,
            } => ReceiverQuiescence::AgentSlot {
                runtime: runtime_id.as_str(),
                boot: boot_id.as_str(),
                slot: slot.as_str(),
                fence: *authority_fence,
            },
            QuiescenceTarget::RetainedRuntime {
                runtime_id,
                boot_id,
                home_identity,
            } => ReceiverQuiescence::RetainedRuntime(ReceiverIdentity {
                runtime: runtime_id.as_str(),
                boot: boot_id.as_str(),
                home: home_identity.as_str(),
            }),
        };
        ReceiverClaim {
            sandbox: self.sandbox_id.as_str(),
            resource,
            target,
            lease: &self.lease,
            epoch: self.owner_epoch,
            generation: self.runtime_generation,
            attempt: self.attempt,
        }
    }

    /// Carry the exact resource kind into rollback authority.
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures rollback_resource_is(&self.resource, result),
    ))]
    pub fn rollback_resource(&self) -> RollbackResource {
        match &self.resource {
            OperationResource::Sandbox => RollbackResource::Sandbox,
            OperationResource::Workspace { .. } => RollbackResource::Workspace,
            OperationResource::Agent(_) => RollbackResource::Agent,
        }
    }

    /// Identify the child named by the operation, or the Sandbox for a parent operation.
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures resource_identifier(self, result),
    ))]
    pub fn resource_id(&self) -> &str {
        match &self.resource {
            OperationResource::Sandbox => self.sandbox_id.as_str(),
            OperationResource::Workspace { id } => id.as_str(),
            OperationResource::Agent(id) => id.as_str(),
        }
    }

    /// Reuse the admitted effect key tree across renewal, replay and takeover.
    // formal: core — The legacy key tree uses string allocation and an opaque digest implementation. The proved resource_id selects the exact identity and ActiveOpLease::effect_keys binds its original fence. | fenced_timeout::context::OperationContext::resource_id
    pub fn keys(&self) -> DeterministicKeyTree {
        self.lease.effect_keys(self.resource_id())
    }

    /// Derive the rollback action key for the pinned target.
    // formal: core — The key library applies the digest to the proved target-specific action and the original operation key tree. | fenced_timeout::context::QuiescenceTarget::rollback_action
    pub fn quiescence_key(&self) -> DerivedOpKey {
        self.keys()
            .supervisor_operation_key(self.quiescence_target.rollback_action())
    }
}

/// The observed identity and version of a provider object.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderObjectVersion {
    pub uid: String,
    pub resource_version: String,
}

impl ProviderObjectVersion {
    /// Borrow the UID and version in provider comparison order.
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures provider_version_fields(self, result),
    ))]
    pub fn identity(&self) -> (&str, &str) {
        (self.uid.as_str(), self.resource_version.as_str())
    }
}

/// The persisted physical target used to establish rollback finality.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(tag = "kind", rename_all = "snake_case"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuiescenceTarget {
    Allocation {
        allocation_id: String,
        claim: Option<ProviderObjectVersion>,
        controller: Option<ProviderObjectVersion>,
    },
    AgentSlot {
        runtime_id: String,
        boot_id: String,
        slot: String,
        authority_fence: u64,
    },
    RetainedRuntime {
        runtime_id: String,
        boot_id: String,
        home_identity: String,
    },
}

impl QuiescenceTarget {
    /// The existing supervisor action label for this kind of pinned target.
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures quiescence_action_is(self, result),
    ))]
    pub fn rollback_action(&self) -> &'static str {
        match self {
            Self::Allocation { .. } => "rollback.fence_allocation",
            Self::AgentSlot { .. } => "rollback.fence_agent_slot",
            Self::RetainedRuntime { .. } => "rollback.fence_runtime_transition",
        }
    }
}

// Rule — Preserve absence and borrow a present provider object's UID and version without swapping them.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures provider_projection(version, result),
))]
pub fn projected_provider_object(version: &Option<ProviderObjectVersion>) -> Option<(&str, &str)> {
    match version {
        None => None,
        Some(record) => Some(record.identity()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cma_sandbox_domain::lease::MajorOpKind;

    #[test]
    fn workspace_context_preserves_identity_and_rejects_an_agent_renewal() {
        let context = OperationContext {
            sandbox_id: SandboxId("sandbox".into()),
            resource: OperationResource::Workspace {
                id: "same-child-id".into(),
            },
            lease: ActiveOpLease::successor(
                None,
                "remove".into(),
                MajorOpKind::RemoveWorkspace,
                "worker".into(),
                100,
            )
            .unwrap(),
            owner_epoch: 3,
            runtime_generation: 5,
            attempt: 7,
            quiescence_target: QuiescenceTarget::RetainedRuntime {
                runtime_id: "runtime".into(),
                boot_id: "boot".into(),
                home_identity: "home".into(),
            },
        };
        assert_eq!(context.resource_id(), "same-child-id");
        assert_eq!(context.rollback_resource(), RollbackResource::Workspace);
        assert!(matches!(
            context.receiver_claim().resource,
            ReceiverResource::Workspace("same-child-id")
        ));
        let agent = OperationContext {
            resource: OperationResource::Agent("same-child-id".into()),
            ..context.clone()
        };
        assert!(!agent.renews_receiver_operation(&context));
        assert!(!crate::receiver::takeover_operation_scope(
            &context.resource,
            1,
            "m",
            "m"
        ));
        assert!(!crate::receiver::allocated_receiver_home_matches(
            &context.resource,
            "sandbox",
            "sandbox",
            "allocation",
            "allocation",
            false,
        ));
    }
}

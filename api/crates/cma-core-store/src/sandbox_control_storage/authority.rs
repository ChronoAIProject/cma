//! The authority of a Sandbox control is proved again by the transaction that uses it.
pub mod rules;

use futures_util::future::BoxFuture;
use layer2_core::{
    resource_access::{ResourceAccessSnapshot, ResourceTarget},
    sandbox::{
        control::{SandboxControlEnvelope, SandboxControlError, SandboxControlRecord},
        Sandbox,
    },
};
use mongodb::ClientSession;
use rules::{control_authority, ControlAuthority::*};

/// An authorization of Layer 2, and how it is asked.
pub struct ControlProof<'p, P> {
    pub authorization: &'p P,
    /// The request that was authorized.
    pub request: for<'a> fn(&'a P) -> &'a SandboxControlEnvelope,
    /// Whether the authorization still permits the request on these rows.
    pub permits: fn(&P, &ResourceAccessSnapshot) -> bool,
}

/// Read the current rows of a resource with its policy and its shares.
pub type ReadResource<S, E> = for<'a> fn(
    &'a S,
    &'a ResourceTarget,
    &'a mut ClientSession,
) -> BoxFuture<'a, Result<ResourceAccessSnapshot, E>>;

/// Hold exactly these rows until the transaction ends.
pub type FenceResource<S, E> = for<'a> fn(
    &'a S,
    &'a ResourceAccessSnapshot,
    &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), E>>;

/// The resource steps that the store of the application still owns.
pub struct ResourceSteps<S, E> {
    pub read: ReadResource<S, E>,
    pub fence: FenceResource<S, E>,
}

// formal: core — Prove a control by the current rows of its resource, and hold those rows for its transaction. | Layer 2 authorization, stored resource rows and MongoDB driver | A changed request is refused before any row is read. Rows that no longer permit the control are refused before any row is held. | sandbox_control_storage::authority::rules::control_authority
pub async fn prove<S, P, E: From<SandboxControlError>>(
    store: &S,
    record: &SandboxControlRecord,
    proof: ControlProof<'_, P>,
    steps: ResourceSteps<S, E>,
    session: &mut ClientSession,
) -> Result<Sandbox, E> {
    let same = (proof.request)(proof.authorization) == &record.envelope;
    let Unread = control_authority(same, None) else {
        return Err(SandboxControlError::Conflict.into());
    };
    let target = record.envelope.target();
    let resource = (steps.read)(store, &target, session).await?;
    let permitted = (proof.permits)(proof.authorization, &resource);
    let Proved = control_authority(same, Some(permitted)) else {
        return Err(SandboxControlError::Conflict.into());
    };
    (steps.fence)(store, &resource, session).await?;
    Ok(resource.lineage.sandbox)
}

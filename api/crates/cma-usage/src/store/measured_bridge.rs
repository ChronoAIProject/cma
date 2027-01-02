use crate::measured_bridge_plan::{
    bridge_parent_allows, bridge_start, BridgeBinding, BridgeParent, BridgeProof,
};
pub use crate::measured_bridge_plan::BridgeResource;
use crate::sandbox_metrics::{Binding, BindingKind};
use crate::store::{
    measured_export_keys as keys,
    measured_export_records::{document, BindingProof},
};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};
use serde::Serialize;

pub trait BridgeResourceRecord: Serialize {
    fn bridge_fields(&self) -> BridgeResource<'_>;
}

pub struct BridgeSource<'a, R> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub resource: R,
}

#[derive(Debug)]
pub enum BridgeError {
    Driver(mongodb::error::Error),
    Unavailable,
}

// formal: core — Apply the exact parent before the MongoDB read and replace the exact prior interval under the caller session.
// | measured_bridge_plan::bridge_parent_allows | measured_bridge_plan::bridge_start
pub async fn retain_binding_bridge<R: BridgeResourceRecord>(
    inventory: &Collection<Document>,
    session: &mut ClientSession,
    binding: &Binding,
    parent: BridgeSource<'_, R>,
    at: u64,
    decode_previous: impl FnOnce(&Document) -> Result<BindingProof<R>, BridgeError>,
) -> Result<(), BridgeError> {
    let compute = binding.kind == BindingKind::Compute;
    if !bridge_parent_allows(
        &BridgeParent {
            sandbox: parent.sandbox,
            owner: parent.owner,
            resource: parent.resource.bridge_fields(),
        },
        &BridgeBinding {
            sandbox: &binding.sandbox_id,
            owner: &binding.owner_subject,
            volume_uid: &binding.volume_uid,
            runtime_generation: binding.runtime_generation,
            compute,
        },
    ) {
        return Err(BridgeError::Unavailable);
    }
    let prefix = keys::bridge(&binding.id);
    let range = keys::page(&prefix, None).map_err(|_| BridgeError::Unavailable)?;
    let row = inventory
        .find_one(range)
        .sort(doc! {"_id":-1})
        .session(&mut *session)
        .await
        .map_err(BridgeError::Driver)?;
    let prior = row.as_ref().map(decode_previous).transpose()?;
    let (id, row) = prepare_bridge_write(binding, parent.resource, at, prior.as_ref(), &prefix)?;
    inventory
        .replace_one(doc! {"_id":id}, row)
        .upsert(true)
        .session(session)
        .await
        .map_err(BridgeError::Driver)?;
    Ok(())
}

// formal: core — Pass both actual resource incarnations and binding identities to the interval rule, then encode that exact start. | measured_bridge_plan::bridge_start
fn prepare_bridge_write<R: BridgeResourceRecord>(
    binding: &Binding,
    resource: R,
    at: u64,
    previous: Option<&BindingProof<R>>,
    prefix: &str,
) -> Result<(Document, Document), BridgeError> {
    let previous_key = previous.map(|old| old.binding.physical_key());
    let binding_key = previous.map(|_| binding.physical_key());
    let previous = previous
        .zip(previous_key.as_deref())
        .map(|(old, physical)| BridgeProof {
            owner: &old.binding.owner_subject,
            physical,
            resource: old.resource.bridge_fields(),
            from: old.verified_from,
            until: old.verified_until,
        });
    let from = bridge_start(
        previous.as_ref(),
        &resource.bridge_fields(),
        &binding.owner_subject,
        binding_key.as_deref().unwrap_or(""),
        binding.kind == BindingKind::Compute,
        at,
    )
    .ok_or(BridgeError::Unavailable)?;
    let proof = BindingProof {
        binding: binding.clone(),
        resource,
        verified_from: from,
        verified_until: at,
    };
    let key = format!("{prefix}{from:016x}");
    let row = document(&key, &proof).map_err(|_| BridgeError::Unavailable)?;
    Ok((keys::id(&key), row))
}

#[cfg(test)]
#[path = "measured_bridge_tests.rs"]
mod tests;

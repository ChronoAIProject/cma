//! Indexed attribution selection and transaction-bound removal of execution evidence.
use super::{
    catalog::InventorySet,
    context::Context,
    execution_scope_rules::{execution_scope_index, ExecutionScopeCandidate},
    Batch, ErasureBlock, Error,
};
use crate::store::resource_access::execution::erasure::{self, EraseError, Scope};
use mongodb::{
    bson::{doc, Bson, Document},
    Database,
};
use std::collections::BTreeSet;

pub(super) fn managed(name: &str) -> bool {
    erasure::COLLECTIONS.contains(&name)
}

pub(super) fn dependency_field(name: &str) -> Option<&'static str> {
    (name == erasure::OPERATIONS).then_some(erasure::SHARE)
}

pub(super) async fn namespaces(db: &Database) -> Result<BTreeSet<String>, Error> {
    Ok(db
        .list_collection_names()
        .authorized_collections(false)
        .filter(doc! {"name":{"$in":erasure::COLLECTIONS}})
        .await
        .map_err(|error| super::optional::failure(error, erasure::GRANTS, "listCollections"))?
        .into_iter()
        .collect())
}

// formal: core — Use the checked execution scope, pass the original row identity to the Access transaction and relay its result. | MongoDB and Access | Preserve the selected subject's exact Sandbox inventory and organization protections and retain the collection-specific transaction verdict. | store::account_erasure::execution_scope_rules::execution_scope_index
pub(super) async fn erase(
    db: &Database,
    collection: &'static str,
    row: &Document,
    contexts: &[Context],
    batch: &mut Batch,
) -> Result<(), Error> {
    let index = execution_scope_for_row(row, contexts).ok_or(Error::InvalidRecord(collection))?;
    let context = &contexts[index];
    let sandboxes: Vec<_> = context
        .sets
        .get(&InventorySet::Sandboxes)
        .into_iter()
        .flatten()
        .map(String::as_str)
        .collect();
    let organization_sandboxes: Vec<_> = context
        .organization_sandboxes
        .iter()
        .map(String::as_str)
        .collect();
    let scope = Scope {
        subject: &context.subject,
        sandboxes: &sandboxes,
        organization_sandboxes: &organization_sandboxes,
    };
    let id = row
        .get_str("_id")
        .map_err(|_| Error::InvalidRecord(collection))?;
    let deleted =
        erasure::erase(db, collection, id, &scope)
            .await
            .map_err(|error| match error {
                EraseError::Retained => Error::blocked(
                    &context.subject,
                    ErasureBlock::UnsupportedResidue {
                        collection: collection.into(),
                    },
                ),
                EraseError::Corrupt => Error::InvalidRecord(collection).attribute(&context.subject),
                EraseError::Capacity => Error::blocked(
                    &context.subject,
                    ErasureBlock::UnsupportedResidue {
                        collection: collection.into(),
                    },
                ),
                EraseError::Mongo(error) => {
                    super::optional::failure(error, collection, "delete transaction")
                }
                EraseError::Unresolved => Error::Store(error.to_string()),
            })?;
    for (name, count) in deleted {
        *batch.deleted.entry(name.into()).or_default() += count;
    }
    Ok(())
}

// formal: core — Supply the scalar owner, Sandbox and actor and each context's lookup of that exact Sandbox. | BSON and BTreeSet | A missing, nonstring or unretained Sandbox has no entry and cannot supply an owner scope. | store::account_erasure::execution_scope_rules::execution_scope_index
fn execution_scope_for_row(row: &Document, contexts: &[Context]) -> Option<usize> {
    let sandbox = super::context::value(row, erasure::SANDBOX).and_then(Bson::as_str);
    let candidates: Vec<_> = contexts
        .iter()
        .map(|context| ExecutionScopeCandidate {
            subject: &context.subject,
            retained_sandbox: sandbox
                .and_then(|id| context.sets.get(&InventorySet::Sandboxes)?.get(id))
                .map(String::as_str),
        })
        .collect();
    execution_scope_index(
        &candidates,
        super::context::value(row, erasure::OWNER).and_then(Bson::as_str),
        sandbox,
        super::context::value(row, erasure::ACTOR).and_then(Bson::as_str),
    )
}

#[cfg(test)]
#[test]
fn execution_prefers_owner_with_sandbox_and_falls_back_to_scalar_actor() {
    let mut actor = Context::default();
    actor.subject = "actor".into();
    actor
        .sets
        .insert(InventorySet::Sandboxes, ["unrelated".into()].into());
    let mut owner = Context::default();
    owner.subject = "owner".into();
    owner.sets.insert(
        InventorySet::Sandboxes,
        ["other".into(), "target".into()].into(),
    );
    let scopes = [actor, owner];
    let own = doc! {"erasure_keys_v1": {
        "owner_subject": "owner", "sandbox_id": "target", "actor_subject": "actor"
    }};
    let missing = doc! {"erasure_keys_v1": {"owner_subject": "owner", "actor_subject": "actor"}};
    let foreign = doc! {"erasure_keys_v1": {
        "owner_subject": "owner", "sandbox_id": "unrelated", "actor_subject": "actor"
    }};
    let malformed = doc! {"erasure_keys_v1": {
        "owner_subject": ["owner"], "sandbox_id": "target", "actor_subject": ["actor"]
    }};
    assert_eq!(execution_scope_for_row(&own, &scopes), Some(1));
    assert_eq!(execution_scope_for_row(&missing, &scopes), Some(0));
    assert_eq!(execution_scope_for_row(&foreign, &scopes), Some(0));
    assert_eq!(execution_scope_for_row(&malformed, &scopes), None);
}

//! Write-fence suggestion completion against the captured Sandbox.

use super::rules::{suggestion_parent_fence, ParentFencePredicate, ParentFenceRefusal};
use crate::CoreStore;
use futures_util::future::BoxFuture;
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};

pub struct ParentFenceInput<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub revision: u64,
    pub generation: Option<u64>,
    pub versions: Document,
}

pub struct ParentFenceWrite<'a> {
    pub sandbox: &'a str,
    pub generation: u64,
    pub predicate: Document,
    pub update: Document,
}

// formal: blocked — Encode the ordered predicates and increment from the verified parent fence plan. | MongoDB BSON | Decided by suggestions::rules::suggestion_parent_fence. | suggestions::parent_fence_preserves_the_ordered_guard_and_update
pub fn parent_fence_write<'a>(
    input: ParentFenceInput<'a>,
) -> Result<ParentFenceWrite<'a>, ParentFenceRefusal> {
    let plan = suggestion_parent_fence(
        input.sandbox,
        input.owner,
        input.revision,
        input.generation,
        input.versions,
    )?;
    let mut predicate = Document::new();
    for (field, value) in plan.predicate {
        let encoded = match value {
            ParentFencePredicate::Text(text) => Bson::String(text.to_owned()),
            ParentFencePredicate::Revision(revision) => Bson::Int64(revision),
            ParentFencePredicate::Schema(versions) => Bson::Document(versions),
            ParentFencePredicate::Exists(exists) => Bson::Document(doc! {"$exists": exists}),
        };
        predicate.insert(field, encoded);
    }
    Ok(ParentFenceWrite {
        sandbox: plan.sandbox,
        generation: plan.generation,
        predicate,
        update: doc! { "$inc": { (plan.increment_field): plan.increment } },
    })
}

impl CoreStore {
    // formal: blocked — Apply the exact parent fence to the owned collection. | MongoDB ClientSession and the guarded-write callback | Decided by suggestions::rules::suggestion_parent_fence. | suggestions::parent_fence_writes_once_on_the_original_session
    pub async fn fence_suggestion_parent<'a, E: From<ParentFenceRefusal>>(
        &self,
        input: ParentFenceInput<'a>,
        session: &mut ClientSession,
        write: impl for<'s> FnOnce(
            Collection<Document>,
            &'s mut ClientSession,
            ParentFenceWrite<'s>,
        ) -> BoxFuture<'s, Result<bool, E>>,
    ) -> Result<bool, E> {
        let fence = parent_fence_write(input)?;
        write(self.sandboxes(), session, fence).await
    }
}

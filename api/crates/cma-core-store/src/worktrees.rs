//! Mongo persistence for worktree aggregates.

use futures_util::TryStreamExt;
use layer2_core::ids::{WorkspaceId, WorktreeId};
use layer2_core::sandbox::store::{Page, PageRequest, SandboxStoreError, MAX_PAGE_SIZE};
use layer2_core::sandbox::Worktree;
use mongodb::bson::{doc, Document};
use mongodb::options::IndexOptions;
use mongodb::{Collection, IndexModel};

use cma_kit_mongo::transactions::is_duplicate_key;
use cma_kit_mongo::{read_record, record_bson, require_version, signed};

use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};

pub mod rules;
use rules::{
    page_read_limit, permits_create, permits_save, textual_mirrors_match, WorktreeMirrors,
};

// formal: no decision — Return the existing three literal index models.
pub fn worktree_indexes() -> Vec<IndexModel> {
    vec![
        IndexModel::builder()
            .keys(doc! { "workspace_id": 1, "name": 1 })
            .options(
                IndexOptions::builder()
                    .name("worktrees_workspace_name".to_string())
                    .unique(true)
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "sandbox_id": 1 })
            .options(
                IndexOptions::builder()
                    .name("worktrees_sandbox".to_string())
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "record.sandbox_id": 1 })
            .build(),
    ]
}

// formal: blocked — Build the versioned envelope with the driver BSON serializer.
pub fn worktree_document(worktree: &Worktree) -> Result<Document, SandboxStoreError> {
    Ok(doc! {
        "_id": worktree.id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "workspace_id": worktree.workspace_id.as_str(),
        "sandbox_id": worktree.sandbox_id.as_str(),
        "owner": worktree.owner.as_str(),
        "name": &worktree.name,
        "status": record_bson(&worktree.status).map_err(SandboxStoreError::Corrupt)?,
        "revision": signed(worktree.revision, "worktree revision")
            .map_err(SandboxStoreError::Corrupt)?,
        "record": record_bson(worktree).map_err(SandboxStoreError::Corrupt)?,
    })
}

// formal: blocked — Decode the BSON record and check its indexed mirrors.
pub fn read_worktree(document: &Document) -> Result<Worktree, SandboxStoreError> {
    let worktree: Worktree =
        read_record(document, DOCUMENT_SCHEMA_VERSION).map_err(SandboxStoreError::Corrupt)?;
    validate_worktree_record(document, worktree)
}

// formal: blocked — Decode the raw inventory row with the same index and version checks.
pub fn read_list_worktree(bytes: &[u8]) -> Result<Worktree, SandboxStoreError> {
    #[derive(serde::Deserialize)]
    struct Row {
        record: Worktree,
        #[serde(flatten)]
        fields: Document,
    }
    let row: Row = tracing::debug_span!(target: "cma.agent_inventory", "bson_decode")
        .in_scope(|| mongodb::bson::deserialize_from_slice(bytes))
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    require_version(&row.fields, DOCUMENT_SCHEMA_VERSION).map_err(SandboxStoreError::Corrupt)?;
    validate_worktree_record(&row.fields, row.record)
}

// formal: blocked — Compare the typed aggregate to the original BSON fields.
fn validate_worktree_record(
    document: &Document,
    worktree: Worktree,
) -> Result<Worktree, SandboxStoreError> {
    let status = record_bson(&worktree.status).map_err(SandboxStoreError::Corrupt)?;
    let revision =
        signed(worktree.revision, "worktree revision").map_err(SandboxStoreError::Corrupt)?;
    let stored = WorktreeMirrors {
        id: document.get_str("_id").ok(),
        workspace: document.get_str("workspace_id").ok(),
        sandbox: document.get_str("sandbox_id").ok(),
        owner: document.get_str("owner").ok(),
        name: document.get_str("name").ok(),
    };
    let value = WorktreeMirrors {
        id: worktree.id.as_str(),
        workspace: worktree.workspace_id.as_str(),
        sandbox: worktree.sandbox_id.as_str(),
        owner: worktree.owner.as_str(),
        name: worktree.name.as_str(),
    };
    if !textual_mirrors_match(stored, value)
        || document.get("status") != Some(&status)
        || document.get_i64("revision").ok() != Some(revision)
    {
        return Err(SandboxStoreError::Corrupt(
            "worktree query fields disagree with its aggregate".into(),
        ));
    }
    Ok(worktree)
}

// formal: blocked — Encode the same BSON envelope and remove its identity field.
pub fn worktree_replacement_fields(worktree: &Worktree) -> Result<Document, SandboxStoreError> {
    let mut document = worktree_document(worktree)?;
    document.remove("_id");
    Ok(document)
}

// formal: blocked — Read the driver result and inspect the retained schema before classifying the miss.
async fn classify_miss(
    collection: &Collection<Document>,
    id: &WorktreeId,
) -> Result<SandboxStoreError, SandboxStoreError> {
    match collection
        .find_one(doc! { "_id": id.as_str() })
        .projection(doc! { "document_schema_version": 1 })
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
    {
        None => Ok(SandboxStoreError::NotFound),
        Some(document) => {
            require_version(&document, DOCUMENT_SCHEMA_VERSION)
                .map_err(SandboxStoreError::Corrupt)?;
            Ok(SandboxStoreError::Conflict)
        }
    }
}

impl CoreStore {
    // formal: blocked — Admit the initial revision and map the Mongo insert response.
    pub async fn create_worktree(&self, worktree: Worktree) -> Result<(), SandboxStoreError> {
        if !permits_create(worktree.revision) {
            return Err(SandboxStoreError::Conflict);
        }
        self.worktree_rows()
            .insert_one(worktree_document(&worktree)?)
            .await
            .map(|_| ())
            .map_err(|error| {
                if is_duplicate_key(&error) {
                    SandboxStoreError::Duplicate
                } else {
                    SandboxStoreError::Unavailable(error.to_string())
                }
            })
    }

    // formal: blocked — Read the existing identity filter and decode the driver response.
    pub async fn get_worktree(
        &self,
        id: &WorktreeId,
    ) -> Result<Option<Worktree>, SandboxStoreError> {
        self.worktree_rows()
            .find_one(doc! { "_id": id.as_str() })
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .as_ref()
            .map(read_worktree)
            .transpose()
    }

    // formal: blocked — Check the revision, perform the existing CAS, and classify its result.
    pub async fn save_worktree(
        &self,
        expected_revision: u64,
        worktree: Worktree,
    ) -> Result<(), SandboxStoreError> {
        if !permits_save(expected_revision, worktree.revision) {
            return Err(SandboxStoreError::Conflict);
        }
        let worktrees = self.worktree_rows();
        let result = worktrees
            .update_one(
                doc! {
                    "_id": worktree.id.as_str(),
                    "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                    "revision": signed(expected_revision, "expected worktree revision")
                        .map_err(|_| SandboxStoreError::Conflict)?,
                    "channel_reuse_cleanup_execution": { "$exists": false },
                },
                doc! { "$set": worktree_replacement_fields(&worktree)? },
            )
            .await
            .map_err(|error| {
                if is_duplicate_key(&error) {
                    SandboxStoreError::Duplicate
                } else {
                    SandboxStoreError::Unavailable(error.to_string())
                }
            })?;
        if result.matched_count == 1 {
            Ok(())
        } else {
            Err(classify_miss(&worktrees, &worktree.id).await?)
        }
    }

    // formal: blocked — Preserve the existing bounded Mongo scan and continuation.
    pub async fn list_worktrees(
        &self,
        workspace_id: &WorkspaceId,
        page: &PageRequest,
    ) -> Result<Page<Worktree>, SandboxStoreError> {
        let limit =
            page_read_limit(page.limit, MAX_PAGE_SIZE).ok_or(SandboxStoreError::InvalidPage)?;
        let mut filter = doc! { "workspace_id": workspace_id.as_str() };
        if let Some(cursor) = &page.cursor {
            filter.insert("_id", doc! { "$gt": cursor });
        }
        let mut cursor = self
            .worktree_rows()
            .find(filter)
            .sort(doc! { "_id": 1 })
            .limit(limit)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        let mut items = Vec::new();
        while let Some(document) = cursor
            .try_next()
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        {
            items.push(read_worktree(&document)?);
        }
        let has_more = items.len() > usize::from(page.limit);
        if has_more {
            items.pop();
        }
        let next = has_more.then(|| {
            items
                .last()
                .expect("a bounded page has a last item")
                .id
                .0
                .clone()
        });
        Ok(Page { items, next })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worktree_name_index_is_unconditionally_unique() {
        let indexes = worktree_indexes();
        let index = &indexes[0];
        assert_eq!(index.keys, doc! { "workspace_id": 1, "name": 1 });
        assert_eq!(index.options.as_ref().unwrap().unique, Some(true));
        assert_eq!(indexes[1].keys, doc! { "sandbox_id": 1 });
        assert_eq!(
            indexes[1].options.as_ref().unwrap().name.as_deref(),
            Some("worktrees_sandbox")
        );
    }
}

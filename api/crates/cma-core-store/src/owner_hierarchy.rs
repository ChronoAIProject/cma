//! Owner pages of Sandboxes, their inventory policy and their child counts.

use futures_util::TryStreamExt;
use layer2_core::ids::{SandboxId, SubjectId};
use layer2_core::sandbox::store::{Page, PageRequest, SandboxStoreError, MAX_PAGE_SIZE};
use layer2_core::sandbox::{HierarchyCounts, Sandbox, SandboxStatus};
use mongodb::bson::{doc, Document};
use mongodb::Collection;

use crate::CoreStore;

pub fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

pub fn owner_filter(
    owner: &SubjectId,
    status: Option<SandboxStatus>,
    exclude_retired: bool,
    cursor: Option<&str>,
) -> Document {
    let mut filter = doc! { "owner": owner.as_str() };
    if let Some(status) = status {
        filter.insert("status", status.name());
    }
    if exclude_retired {
        filter.insert("$and", vec![doc! { "status": { "$ne": "retired" } }]);
    }
    if let Some(cursor) = cursor {
        filter.insert("_id", doc! { "$gt": cursor });
    }
    filter
}

/// Check the joined policy of one page row. `personal` reads whether a policy names the Sandbox owner.
pub fn validate_inventory_policy<E>(
    document: &Document,
    sandbox: &Sandbox,
    personal: impl FnOnce(&Document, &Sandbox) -> Result<bool, E>,
) -> Result<(), SandboxStoreError> {
    let policies = document
        .get_array("inventory_policy")
        .map_err(|_| SandboxStoreError::Corrupt("missing inventory policy lookup".into()))?;
    if policies.len() > 1 {
        return Err(SandboxStoreError::Corrupt(
            "duplicate inventory policy".into(),
        ));
    }
    if let Some(policy) = policies.first() {
        let policy = policy
            .as_document()
            .ok_or_else(|| SandboxStoreError::Corrupt("invalid inventory policy".into()))?;
        let personal = personal(policy, sandbox)
            .map_err(|_| SandboxStoreError::Corrupt("invalid inventory ownership policy".into()))?;
        if !personal {
            return Err(SandboxStoreError::Corrupt(
                "personal inventory selected an organization".into(),
            ));
        }
    }
    Ok(())
}

async fn count(
    collection: &Collection<Document>,
    filter: Document,
) -> Result<u64, SandboxStoreError> {
    collection
        .count_documents(filter)
        .await
        .map_err(unavailable)
}

/// The application readers of one owner page row.
#[derive(Clone, Copy)]
pub struct OwnerRowReaders {
    pub read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    pub validate_policy: fn(&Document, &Sandbox) -> Result<(), SandboxStoreError>,
}

impl CoreStore {
    pub async fn hierarchy_counts(
        &self,
        id: &SandboxId,
    ) -> Result<HierarchyCounts, SandboxStoreError> {
        let filter = || doc! { "sandbox_id": id.as_str() };
        let (workspaces, worktrees, agents) =
            (self.workspace_rows(), self.worktree_rows(), self.agents());
        let (workspaces, worktrees, agents) = tokio::try_join!(
            count(&workspaces, filter()),
            count(&worktrees, filter()),
            count(&agents, filter()),
        )?;
        Ok(HierarchyCounts {
            workspaces,
            worktrees,
            agents,
        })
    }

    /// List one page of Sandboxes and leave out those that an organization owns.
    pub async fn owner_sandbox_page(
        &self,
        filter: Document,
        page: &PageRequest,
        policies: &str,
        readers: OwnerRowReaders,
    ) -> Result<Page<Sandbox>, SandboxStoreError> {
        if page.limit == 0 || page.limit > MAX_PAGE_SIZE {
            return Err(SandboxStoreError::InvalidPage);
        }
        let mut cursor = self.sandboxes().aggregate(vec![
            doc! {"$match":filter},
            doc! {"$sort":{"_id":1}},
            doc! {"$lookup":{"from":policies,"localField":"_id","foreignField":"_id","as":"inventory_policy"}},
            doc! {"$match":{"inventory_policy.owner_kind":{"$ne":"organization"}}},
            doc! {"$limit":i64::from(page.limit)+1},
        ]).max_time(std::time::Duration::from_secs(10)).await.map_err(unavailable)?;
        let mut items = Vec::new();
        while let Some(document) = cursor.try_next().await.map_err(unavailable)? {
            let sandbox = (readers.read_sandbox)(&document)?;
            (readers.validate_policy)(&document, &sandbox)?;
            items.push(sandbox);
        }
        let has_more = items.len() > usize::from(page.limit);
        if has_more {
            items.pop();
        }
        let next = has_more.then(|| {
            items
                .last()
                .expect("a bounded page has a last sandbox")
                .id
                .to_string()
        });
        Ok(Page { items, next })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_filter_applies_status_before_cursor_pagination() {
        assert_eq!(
            owner_filter(
                &SubjectId::new("owner-a"),
                Some(SandboxStatus::Paused),
                false,
                Some("sbx_after"),
            ),
            doc! {
                "owner": "owner-a",
                "status": "paused",
                "_id": { "$gt": "sbx_after" },
            }
        );
        assert_eq!(
            owner_filter(&SubjectId::new("owner-a"), None, false, None),
            doc! { "owner": "owner-a" }
        );
    }
}

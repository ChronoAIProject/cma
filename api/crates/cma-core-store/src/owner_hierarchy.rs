//! Owner pages of Sandboxes, their inventory policy and their child counts.

use futures_util::TryStreamExt;
use layer2_core::ids::{SandboxId, SubjectId};
use layer2_core::sandbox::store::{Page, PageRequest, SandboxStoreError, MAX_PAGE_SIZE};
use layer2_core::sandbox::{HierarchyCounts, Sandbox, SandboxStatus};
use mongodb::bson::{doc, Document};
use mongodb::Collection;

use crate::worktrees::rules::{finish_page, page_read_limit};
use crate::CoreStore;

pub mod rules;

use rules::{inventory_policy_refusal, page_conditions, PolicyOwner, PolicyRefusal};

// formal: no decision — Report a driver failure as unavailable.
pub fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

// formal: core — Narrow the owner filter by the supplied status, retirement clause and cursor. | BSON Document | Write each clause only when the rule keeps it, under the stored status name. | owner_hierarchy::rules::page_conditions
pub fn owner_filter(
    owner: &SubjectId,
    status: Option<SandboxStatus>,
    exclude_retired: bool,
    cursor: Option<&str>,
) -> Document {
    let conditions = page_conditions(status.map(SandboxStatus::name), exclude_retired, cursor);
    let mut filter = doc! { "owner": owner.as_str() };
    if let Some(status) = conditions.status {
        filter.insert("status", status);
    }
    if conditions.skips_retired {
        filter.insert("$and", vec![doc! { "status": { "$ne": "retired" } }]);
    }
    if let Some(after) = conditions.after {
        filter.insert("_id", doc! { "$gt": after });
    }
    filter
}

/// Check the joined policy of one page row. `personal` reads whether a policy names the Sandbox owner.
// formal: core — Deliver the row of a Sandbox that no organization owns. | BSON Document and policy reader | Read only the first joined policy and keep each original refusal. | owner_hierarchy::rules::inventory_policy_refusal
pub fn validate_inventory_policy<E>(
    document: &Document,
    sandbox: &Sandbox,
    personal: impl FnOnce(&Document, &Sandbox) -> Result<bool, E>,
) -> Result<(), SandboxStoreError> {
    let policies = document
        .get_array("inventory_policy")
        .map_err(|_| SandboxStoreError::Corrupt("missing inventory policy lookup".into()))?;
    let first = policies.first().map(|policy| match policy.as_document() {
        None => PolicyOwner::Malformed,
        Some(policy) => match personal(policy, sandbox) {
            Err(_) => PolicyOwner::Unreadable,
            Ok(false) => PolicyOwner::Organization,
            Ok(true) => PolicyOwner::Person,
        },
    });
    let reason = match inventory_policy_refusal(policies.len(), first) {
        None => return Ok(()),
        Some(PolicyRefusal::Duplicate) => "duplicate inventory policy",
        Some(PolicyRefusal::Malformed) => "invalid inventory policy",
        Some(PolicyRefusal::Unreadable) => "invalid inventory ownership policy",
        Some(PolicyRefusal::Organization) => "personal inventory selected an organization",
    };
    Err(SandboxStoreError::Corrupt(reason.into()))
}

// formal: no decision — Count the rows of one filter.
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
    // formal: no decision — Count the three child collections of one Sandbox at the same time.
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
    // formal: core — List one bounded owner page in identity order. | MongoDB cursor | Request one extra row, check the policy of every row and continue only when the extra row exists. Also decided by worktrees::rules::finish_page. | worktrees::rules::page_read_limit
    pub async fn owner_sandbox_page(
        &self,
        filter: Document,
        page: &PageRequest,
        policies: &str,
        readers: OwnerRowReaders,
    ) -> Result<Page<Sandbox>, SandboxStoreError> {
        let limit =
            page_read_limit(page.limit, MAX_PAGE_SIZE).ok_or(SandboxStoreError::InvalidPage)?;
        let mut cursor = self.sandboxes().aggregate(vec![
            doc! {"$match":filter},
            doc! {"$sort":{"_id":1}},
            doc! {"$lookup":{"from":policies,"localField":"_id","foreignField":"_id","as":"inventory_policy"}},
            doc! {"$match":{"inventory_policy.owner_kind":{"$ne":"organization"}}},
            doc! {"$limit":limit},
        ]).max_time(std::time::Duration::from_secs(10)).await.map_err(unavailable)?;
        let mut items = Vec::new();
        while let Some(document) = cursor.try_next().await.map_err(unavailable)? {
            let sandbox = (readers.read_sandbox)(&document)?;
            (readers.validate_policy)(&document, &sandbox)?;
            items.push(sandbox);
        }
        let (items, continuation) = finish_page(items, page.limit);
        let next = continuation.map(|index| items[index].id.to_string());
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

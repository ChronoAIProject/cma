//! Discover retiring parents without holding up a whole page on a damaged lease.
use super::*;
use layer2_core::SubjectId;

#[derive(serde::Deserialize)]
pub(crate) struct SealedRetirement {
    #[serde(rename = "_id")]
    pub(crate) sandbox_id: SandboxId,
    pub(crate) owner: SubjectId,
    pub(crate) shard_id: u16,
    pub(crate) needs_operator_seal: bool,
    pub(crate) op_lease: layer2_core::sandbox::lifecycle::ActiveOpLease,
}

#[derive(Default)]
pub(crate) struct RetirementPage {
    pub(crate) rows: Vec<SealedRetirement>,
    pub(crate) next: Option<ScopedCursor<SandboxId>>,
}

impl MongoSandboxStore {
    pub(crate) async fn due_sealed_retirements(
        &self,
        scope: &WorkScope<'_>,
        after: Option<&ScopedCursor<SandboxId>>,
        limit: u16,
    ) -> Result<RetirementPage, SandboxStoreError> {
        let filter = doc! {
            "status": "retiring",
            "$or": [
                { "retirement_seal.receipt": { "$type": "object" } },
                {
                    "retirement_seal": { "$exists": false },
                    "operator_retirement_admission.op_id": { "$type": "string" },
                    "operator_retirement_admission.op_fence": { "$type": ["int", "long"] },
                    "$expr": { "$and": [
                        { "$eq": ["$operator_retirement_admission.op_id", "$op_lease.op_id"] },
                        { "$eq": ["$operator_retirement_admission.op_fence", "$op_lease.op_fence"] },
                    ] },
                },
            ],
        };
        self.retirement_page(scope, after, limit, filter).await
    }

    pub(in crate::store) async fn retirement_page(
        &self,
        scope: &WorkScope<'_>,
        after: Option<&ScopedCursor<SandboxId>>,
        limit: u16,
        mut filter: Document,
    ) -> Result<RetirementPage, SandboxStoreError> {
        if limit == 0
            || limit > MAX_PAGE_SIZE
            || after.is_some_and(|cursor| !scope.accepts_cursor(cursor))
        {
            return Err(SandboxStoreError::InvalidPage);
        }
        if scope.buckets.is_empty() {
            return Ok(RetirementPage::default());
        }
        filter.extend(doc! {
            "_id": {"$type":"string"},
            "shard_id": { "$in": scope.buckets.iter().copied().map(i32::from).collect::<Vec<_>>() },
            "op_lease.op_kind": "retire_sandbox",
        });
        if let Some(cursor) = after {
            filter.insert("_id", doc! { "$gt": cursor.after.as_str() });
        }
        let mut cursor = self
            .sandboxes
            .clone_with_type::<SealedRetirement>()
            .find(crate::store::sandbox_quarantine::exclude(filter))
            .projection(doc! { "_id": 1, "owner": 1, "shard_id": 1, "op_lease": 1,
                "needs_operator_seal": { "$eq": [{ "$type": "$retirement_seal" }, "missing"] },
            })
            .sort(doc! { "_id": 1 })
            .limit(i64::from(limit))
            .await
            .map_err(discovery_unavailable)?;
        let mut page = RetirementPage::default();
        for position in 1..=limit {
            if !cursor.advance().await.map_err(discovery_unavailable)? {
                break;
            }
            // Advance on the scanned page even if its last lease cannot be decoded.
            if position == limit {
                page.next = cursor.current().get_str("_id").ok().map(|id| ScopedCursor {
                    placement_revision: scope.placement_revision,
                    after: SandboxId(id.to_owned()),
                });
            }
            match cursor.deserialize_current() {
                Ok(candidate) => page.rows.push(candidate),
                Err(_) => {
                    let id = cursor.current().get_str("_id").ok().map(Bson::from);
                    crate::store::schema::log_held_document("sandboxes", id.as_ref());
                }
            }
        }
        Ok(page)
    }
}

//! Ordinary worker writes retain the claim captured before the effect.

use cma_kit_mongo::{retry::contention_backoff, transactions::is_transient};
use layer2_core::sandbox::store::{ClaimedWork, SandboxStoreError, WorkAuthority};
use layer2_core::sandbox::{Sandbox, Workspace};
use mongodb::bson::{doc, Bson, Document};
use tokio::time::Instant;

use crate::sandbox_storage::{record_bson, retirement_receipt::TRANSACTION_ATTEMPTS, signed};
use crate::work_claim_authority::{sandbox_claim, without_ledger_maintenance, workspace_claim};
use crate::work_lease_parent::{advancing_fence, fence_increment, fence_parent_transaction};
use crate::work_schema::envelope;
use crate::worktrees::rules::cas_matched_one;
use crate::CoreStore;

pub mod rules;
use rules::{
    any_claim_holds_workspace, claim_applies, claimed_collection, collection_claim, domain_report,
    renewal_is_covered, sandbox_write_carries_the_fence, shortest_deadline, write_is_retried,
    ClaimedCollection, ClaimedRow, FenceFailure, RenewalClaim, WorkspaceCustody,
};

// formal: no decision — Name the fields of one Workspace that a claim fixes.
fn custody(row: &Workspace) -> WorkspaceCustody<'_> {
    let lease = row.work.lease.as_ref();
    WorkspaceCustody {
        id: row.id.as_str(),
        owner: row.owner.as_str(),
        sandbox: row.sandbox_id.as_str(),
        status: row.status.name(),
        lease: lease.map(|lease| (lease.holder.as_str(), lease.fence)),
    }
}

// formal: core — Bound a Workspace write by the shortest deadline of the current claims. | work authority chain and clock | Apply a deadline only to a write under the exact claim. The authority chain refuses an ended claim. | work_publication::rules::any_claim_holds_workspace
pub fn workspace_deadline(workspace: &Workspace) -> Result<Option<Instant>, SandboxStoreError> {
    let chain = WorkAuthority::current()?;
    let claims: Vec<_> = (chain.iter())
        .map(|authority| match authority.claimed() {
            ClaimedWork::Workspace(claimed) => Some(custody(claimed)),
            ClaimedWork::Sandbox(_) => None,
        })
        .collect();
    if !any_claim_holds_workspace(&claims, custody(workspace)) {
        return Ok(None);
    }
    let deadlines = (chain.iter())
        .map(WorkAuthority::deadline)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(shortest_deadline(&deadlines, |left, right| left < right).copied())
}

// formal: core — Repeat a Workspace write that MongoDB aborted, within the deadline of its claim. | MongoDB driver and clock | cma_kit_mongo::transactions::is_transient reads the abort label. A refusal of the store inside a driver error stays that refusal. | work_publication::rules::write_is_retried
pub async fn retry_workspace_write<T, F>(
    deadline: Option<Instant>,
    stage: &'static str,
    mut write: impl FnMut() -> F,
) -> Result<T, SandboxStoreError>
where
    F: std::future::Future<Output = Result<T, FenceError>>,
{
    let Some(deadline) = deadline else {
        return write().await.map_err(FenceError::into_domain);
    };
    for attempt in 0..TRANSACTION_ATTEMPTS {
        // The deadline is a point in time, so it bounds all attempts and their pauses together.
        let written = tokio::time::timeout_at(deadline, async {
            contention_backoff(attempt).await;
            WorkAuthority::current()?;
            Ok::<_, SandboxStoreError>(write().await)
        })
        .await
        .map_err(|_| SandboxStoreError::Conflict)??;
        match written {
            Err(FenceError::Driver(error))
                if write_is_retried(attempt, TRANSACTION_ATTEMPTS, is_transient(&error)) =>
            {
                tracing::debug!(
                    target: "cma::store::work_publication",
                    stage,
                    attempt = attempt + 1,
                    remaining_ms = deadline
                        .saturating_duration_since(Instant::now())
                        .as_millis() as u64,
                    "Retrying known-aborted Workspace transaction"
                );
            }
            Err(FenceError::Driver(error)) => {
                // The shared transaction opener wraps a durable fence
                // refusal in a driver custom error.
                return Err(error
                    .get_custom::<SandboxStoreError>()
                    .cloned()
                    .unwrap_or_else(|| FenceError::Driver(error).into_domain()));
            }
            result => return result.map_err(FenceError::into_domain),
        }
    }
    unreachable!("the final transaction attempt returns its result")
}

// formal: core — Exclude rows under ledger maintenance and apply the current claims. | BSON Document and work authority chain | The rule decides in constrain. | work_publication::rules::claim_applies
pub fn sandbox(filter: Document, id: &str) -> Result<Document, SandboxStoreError> {
    constrain(
        without_ledger_maintenance(filter),
        id,
        ClaimedCollection::Sandboxes,
    )
}

// formal: core — Apply the current claims to one Workspace row. | BSON Document and work authority chain | The rule decides in constrain. | work_publication::rules::claim_applies
pub fn workspace(filter: Document, id: &str) -> Result<Document, SandboxStoreError> {
    constrain(filter, id, ClaimedCollection::Workspaces)
}

// formal: core — Add the claims that bind this row to its selector. | BSON Document and work authority chain | Keep the selector unchanged when no claim binds the row. | work_publication::rules::claim_applies
fn constrain(
    filter: Document,
    id: &str,
    collection: ClaimedCollection,
) -> Result<Document, SandboxStoreError> {
    let mut conditions = vec![filter];
    for authority in WorkAuthority::current()? {
        conditions.push(match authority.claimed() {
            ClaimedWork::Sandbox(row)
                if claim_applies(ClaimedRow::Sandbox(row.id.as_str()), collection, id) =>
            {
                sandbox_claim(row)?
            }
            ClaimedWork::Workspace(row)
                if claim_applies(ClaimedRow::Workspace(row.id.as_str()), collection, id) =>
            {
                workspace_claim(row)?
            }
            _ => continue,
        });
    }
    if conditions.len() == 1 {
        Ok(conditions.remove(0))
    } else {
        Ok(doc! {"$and":conditions})
    }
}

/// Workspace effects retain the parent runtime observed before dispatch.
/// Metadata revisions and ordinary parent renewal may advance independently.
// formal: core — Bind a write of the parent to the runtime observed before dispatch. | BSON Document and work authority chain | Match runtime, status, credential and operation lease of the captured parent, and no revision. | work_publication::rules::claim_applies
pub fn parent(filter: Document, id: &str) -> Result<Document, SandboxStoreError> {
    let mut conditions = vec![filter];
    for authority in WorkAuthority::current()? {
        let Some(parent) = authority.parent() else {
            continue;
        };
        if !claim_applies(
            ClaimedRow::Sandbox(parent.id.as_str()),
            ClaimedCollection::Sandboxes,
            id,
        ) {
            continue;
        }
        let bson = |value| {
            mongodb::bson::serialize_to_bson(value)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
        };
        let mut parent_filter = doc! {
            "_id":id, "owner":parent.owner.as_str(), "record.owner":parent.owner.as_str(),
            "record.runtime":bson(&parent.runtime)?,
            "record.status":mongodb::bson::serialize_to_bson(&parent.status)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?,
            "record.credential.key_generation":i64::try_from(parent.credential.key_generation)
                .map_err(|_| SandboxStoreError::Conflict)?,
            "record.credential.delivered":parent.credential.delivered,
            "record.lifecycle.runtime_generation_high_water":i64::try_from(parent.lifecycle.runtime_generation_high_water)
                .map_err(|_| SandboxStoreError::Conflict)?,
        };
        if let Some(lease) = parent.operation_lease() {
            parent_filter.extend(doc! {
                "op_lease.op_id": &lease.op_id,
                "op_lease.op_kind": record_bson(&lease.op_kind)
                    .map_err(SandboxStoreError::Corrupt)?,
                "op_lease.op_fence": signed(lease.op_fence, "Workspace parent operation fence")
                    .map_err(|_| SandboxStoreError::Conflict)?,
                "op_lease.owner_member": &lease.owner_member,
                "op_lease.phase": record_bson(&lease.phase)
                    .map_err(SandboxStoreError::Corrupt)?,
                "op_lease.deadline_at_ms": lease.deadline_at_ms,
            });
        } else {
            parent_filter.insert("op_lease", Bson::Null);
        }
        conditions.push(parent_filter);
    }
    Ok(if conditions.len() == 1 {
        conditions.remove(0)
    } else {
        doc! {"$and":conditions}
    })
}

/// Apply the original claim to generic aggregate writes without restricting
/// unrelated rows or borrowing an Agent's separate ownership authority.
// formal: core — Bind the claimed row in a generic write and leave the other rows free. | BSON Document and work authority chain | Exclude Sandbox rows under ledger maintenance. Also decided by work_publication::rules::claimed_collection. | work_publication::rules::collection_claim
pub fn for_collection(
    rows: &mongodb::Collection<Document>,
    filter: Document,
) -> Result<Document, SandboxStoreError> {
    let filter = envelope::for_collection(rows, filter);
    let collection = claimed_collection(rows.name());
    let mut conditions = vec![match collection {
        Some(ClaimedCollection::Sandboxes) => without_ledger_maintenance(filter),
        _ => filter,
    }];
    for authority in WorkAuthority::current()? {
        let claimed = authority.claimed();
        let row = match claimed {
            ClaimedWork::Sandbox(row) => ClaimedRow::Sandbox(row.id.as_str()),
            ClaimedWork::Workspace(row) => ClaimedRow::Workspace(row.id.as_str()),
        };
        let Some(id) = collection_claim(row, collection) else {
            continue;
        };
        let claim = match claimed {
            ClaimedWork::Sandbox(row) => sandbox_claim(row)?,
            ClaimedWork::Workspace(row) => workspace_claim(row)?,
        };
        conditions.push(doc! {"$or":[{"_id":{"$ne":id}},claim]});
    }
    Ok(if conditions.len() == 1 {
        conditions.remove(0)
    } else {
        doc! {"$and":conditions}
    })
}

/// Preserve driver labels until the transaction root decides whether an abort
/// permits a fresh snapshot. Domain authority refusals are never retry evidence.
pub type FenceError = FenceFailure<SandboxStoreError, mongodb::error::Error>;

impl From<SandboxStoreError> for FenceFailure<SandboxStoreError, mongodb::error::Error> {
    // formal: no decision — Keep the error in its variant.
    fn from(error: SandboxStoreError) -> Self {
        Self::Domain(error)
    }
}

impl From<mongodb::error::Error> for FenceFailure<SandboxStoreError, mongodb::error::Error> {
    // formal: no decision — Keep the error in its variant.
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}

impl FenceFailure<SandboxStoreError, mongodb::error::Error> {
    // formal: core — Report a refusal of the store and hide the detail of a driver failure. | MongoDB error type | The driver error stays generic in the rule. | work_publication::rules::domain_report
    pub fn into_domain(self) -> SandboxStoreError {
        let unavailable = SandboxStoreError::Unavailable("work authority fence unavailable".into());
        domain_report(self, unavailable)
    }
}

/// Each worker transaction writes its original authority row. This includes
/// transactions that publish only to a parent/child or an event collection.
/// A competing renewal/takeover then conflicts with the same transaction;
/// revision CAS on a different aggregate is never substituted for work custody.
/// Typed transaction callers retain the original driver error and all labels.
// formal: core — Advance the fence of every claimed row in the caller transaction. | MongoDB session | Fence the parent of a claimed Workspace first and refuse when one row does not match. Also decided by work_lease_parent::rules::parent_renewal_allowed. | worktrees::rules::cas_matched_one
pub async fn fence_transaction(
    store: &CoreStore,
    session: &mut mongodb::ClientSession,
    create_owns_workspace: fn(&Document, &Workspace) -> bool,
    read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
) -> Result<(), FenceError> {
    for authority in WorkAuthority::current()? {
        let (rows, identity) = match authority.claimed() {
            ClaimedWork::Sandbox(row) => (store.sandboxes(), sandbox_claim(row)?),
            ClaimedWork::Workspace(row) => {
                let fenced = fence_parent_transaction::<FenceError>(
                    &store.sandboxes(),
                    row,
                    session,
                    create_owns_workspace,
                    read_sandbox,
                    constrain_parent,
                )
                .await?;
                if !fenced {
                    return Err(SandboxStoreError::Conflict.into());
                }
                (store.workspace_rows(), workspace_claim(row)?)
            }
        };
        let result = rows
            .update_one(
                fence_condition(identity),
                fence_increment("work_publication_fence"),
            )
            .session(&mut *session)
            .await?;
        if !cas_matched_one(result.matched_count) {
            return Err(SandboxStoreError::Conflict.into());
        }
    }
    Ok(())
}

/// The selector of the parent that a claimed Workspace fences.
// formal: core — Join the claim, the captured parent and the accepted envelope versions in one selector. | BSON Document and work authority chain | Pass a refusal on. Also decided by work_schema::envelope::rules::version_is_widened. | work_publication::rules::claim_applies
pub fn constrain_parent(filter: Document, id: &str) -> Result<Document, SandboxStoreError> {
    let filter = sandbox(filter, id)?;
    let filter = parent(filter, id)?;
    Ok(envelope::query(filter))
}

/// Report that the current work claims exactly this Workspace row with its captured parent.
// formal: core — Reuse the parent fence of the scope for the renewal of the exact claimed Workspace. | work authority chain | Lend the claimed and the renewed Workspace with the complete field comparison of layer2-core. | work_publication::rules::renewal_is_covered
pub fn renewal_parent_is_covered(claimed: &Workspace) -> Result<bool, SandboxStoreError> {
    let chain = WorkAuthority::current()?;
    let first = chain.first();
    // Parent bootstrap eligibility reads more than the Workspace lease identity.
    let renewal = RenewalClaim {
        claims: chain.len(),
        claimed: first.and_then(|authority| match authority.claimed() {
            ClaimedWork::Workspace(row) => Some(row.as_ref()),
            ClaimedWork::Sandbox(_) => None,
        }),
        parent: first.and_then(WorkAuthority::parent),
        renewed: claimed,
    };
    Ok(renewal_is_covered(&renewal, Workspace::eq))
}

/// When the current work claims exactly `sandbox_id`, return
/// the identical `sandboxes` predicate that `fence_transaction` enforces so a
/// single-`bulk_write` transaction can fold `$inc: { work_publication_fence: 1 }`
/// into its `sandboxes` write without paying two extra RTTs.
// formal: core — Give the fence condition that one Sandbox write can carry itself. | BSON Document and work authority chain | An absent or unrelated claim gives no selector. An ended claim or a claim that cannot be rendered forwards its error. | work_publication::rules::sandbox_write_carries_the_fence
pub fn folded_sandbox_fence(sandbox_id: &str) -> Result<Option<Document>, SandboxStoreError> {
    let chain = WorkAuthority::current()?;
    let Some(ClaimedWork::Sandbox(row)) = chain.first().map(WorkAuthority::claimed) else {
        return Ok(None);
    };
    let claim = ClaimedRow::Sandbox(row.id.as_str());
    if !sandbox_write_carries_the_fence(chain.len(), Some(claim), sandbox_id) {
        return Ok(None);
    }
    Ok(Some(fence_condition(sandbox_claim(row)?)))
}

// formal: core — Select the claimed row with an accepted version while its publication fence can advance. | BSON Document | Use the same fence terms as the renewal of a parent. | work_lease_parent::rules::next_fence_step
fn fence_condition(identity: Document) -> Document {
    doc! {"$and":[identity,{
        "document_schema_version":envelope::versions(),
        "$or":advancing_fence("work_publication_fence"),
    }]}
}

use super::{
    conflict, corrupt, guarded, signed, ActiveImageUpdate, ApplyError, ImageUpdateTarget,
    MongoSandboxStore, Sandbox,
};
use crate::store::agent_log_segments::transaction_scope::{StoreScope, TransactionScope};
use cma_am_mongo_primitives::guarded::{check_fence, lifecycle_admission_filter, FenceCheck};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{SandboxLifecycleBlocker, SandboxStatus};
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::ClientSession;

// A live retained boot rejects a different manager at its incumbent epoch.
// The caller keeps using the observed epoch as the compare-and-set predicate.
pub(in crate::store) fn receiver_epoch(
    row: &Document,
    current: &Sandbox,
    member: &str,
    observed_epoch: i64,
) -> Result<i64, ApplyError> {
    let previous_operation_member = current
        .operation_lease()
        .map(|lease| lease.owner_member.as_str());
    let credential_member = match row.get("active_credential_receiver") {
        None | Some(Bson::Null) => None,
        Some(Bson::Document(grant)) => {
            let epoch = match grant.get("epoch") {
                Some(Bson::Int32(epoch)) => i64::from(*epoch),
                Some(Bson::Int64(epoch)) => *epoch,
                _ => return Err(conflict()),
            };
            if epoch <= 0 || epoch > observed_epoch {
                return Err(conflict());
            }
            if epoch == observed_epoch {
                Some(
                    grant
                        .get_str("member")
                        .ok()
                        .filter(|member| !member.is_empty())
                        .ok_or_else(conflict)?,
                )
            } else {
                None
            }
        }
        _ => return Err(conflict()),
    };
    if [previous_operation_member, credential_member]
        .into_iter()
        .flatten()
        .any(|previous| previous != member)
    {
        return observed_epoch.checked_add(1).ok_or_else(conflict);
    }
    Ok(observed_epoch)
}

pub(super) async fn stage_active(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    current: &Sandbox,
    row: &Document,
    lease: &ActiveOpLease,
    epoch: i64,
    (mut fields, reset): (Document, Document),
) -> Result<(), ApplyError> {
    fields.insert(
        "op_lease",
        bson::serialize_to_bson(lease).map_err(|error| corrupt(error.to_string()))?,
    );
    let expected_fence = current.operation_lease().map(|previous| previous.op_fence);
    let previous = row.get("op_lease").cloned().unwrap_or(Bson::Null);
    let predicate = doc! {
        "owner": current.owner.as_str(),
        "revision": signed(current.revision, "image update revision").map_err(corrupt)?,
        "$expr": { "$and": [
            { "$eq": [{ "$ifNull": ["$op_lease", null] }, { "$literal": previous }] },
            { "$eq": [{ "$ifNull": ["$owner_epoch", 1_i64] }, epoch] },
            { "$lt": [{ "$toLong": "$$NOW" }, lease.lease_until_ms] },
            { "$lt": [{ "$toLong": "$$NOW" }, lease.deadline_at_ms] },
        ] },
    };
    let filter = lifecycle_admission_filter(
        current.id.as_str(),
        expected_fence,
        current.status.as_str(),
        predicate,
    )
    .map_err(guarded)?;
    let write = store
        .sandboxes
        .update_one(filter, doc! { "$set": fields, "$unset": reset })
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    if write.matched_count == 1 {
        return Ok(());
    }
    match check_fence(
        &store.sandboxes,
        session,
        current.id.as_str(),
        expected_fence.unwrap_or_default(),
    )
    .await
    .map_err(guarded)?
    {
        FenceCheck::StaleFence => Err(conflict()),
        FenceCheck::Current | FenceCheck::Superseded => Err(superseded(current.status)),
    }
}

pub(super) fn superseded(status: SandboxStatus) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::LifecycleBusy {
        status,
        reason: SandboxLifecycleBlocker::WorkInProgress,
    })
}

impl MongoSandboxStore {
    /// Stage the exact Active admission and child parking in one scope.
    /// The caller retains the session to write its own receipt before commit.
    pub(in crate::store) async fn stage_active_image_update_with_agents<'session>(
        &self,
        scope: TransactionScope<'session>,
        expected: &Sandbox,
        request: ActiveImageUpdate<'_>,
    ) -> Result<
        (
            &'session mut ClientSession,
            Sandbox,
            ActiveOpLease,
            ImageUpdateTarget,
        ),
        ApplyError,
    > {
        self.stage_active_image_update_with_evidence(scope, expected, request, None)
            .await
    }

    /// Stage the maintenance evidence in the same admission as the child parking.
    pub(in crate::store) async fn stage_active_image_update_with_evidence<'session>(
        &self,
        mut scope: TransactionScope<'session>,
        expected: &Sandbox,
        request: ActiveImageUpdate<'_>,
        evidence: Option<&Sandbox>,
    ) -> Result<
        (
            &'session mut ClientSession,
            Sandbox,
            ActiveOpLease,
            ImageUpdateTarget,
        ),
        ApplyError,
    > {
        let at = request.at;
        let (next, lease, target) = scope
            .stage_active_image_update(self, expected, request, evidence)
            .await?;
        let session = self
            .park_idle_retained_update_agents(scope, &next, &lease, at)
            .await?;
        Ok((session, next, lease, target))
    }
}

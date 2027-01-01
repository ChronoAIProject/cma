//! Read what a cold Create sent, and prove that its one pool claim is gone.

use super::cold_allocation_rules::{
    allocation_is_read, claim_absence, claim_finality, claim_guard_is_read, claim_is_absent,
    cleanup_is_own, cold_allocation, debt_origin_is_valid, first_send_is_open, own_dispatch,
    send_is_recorded, unbound_route, ClaimFinality, ClaimPost, CleanupOwner, ColdAllocation,
    GuardSettlement, StoredMarker, UnboundRoute,
};
use super::rules::rollback_window;
use super::{corrupt, unavailable};
use crate::create_rollback::cold_receiver::ALLOCATION_DISPATCH;
use crate::create_rollback::create_allocation_dispatch::rules::allocation_marker_forms;
use crate::create_rollback::create_allocation_dispatch::{
    cold_allocation_dispatch, cold_dispatch, journaled_cold_allocation_dispatch, refused_dispatch,
    render_marker,
};
use crate::create_rollback::terminal_receipt::DETACHED_AUTHORITY;
use crate::create_rollback::{V2ClaimGuardRecord, V2_CLAIM_GUARD};
use crate::sandbox_storage::executing_home_recovery::guard_matches_operation;
use crate::work_schema::numbered_phase::operation_phase_filter;
use crate::CoreStore;
use cma_operation_runner::fenced_timeout::OperationContext;
use cma_sandbox_domain::OpExecPhase;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::{CompensationDebtKind, DeterministicKeyTree};
use mongodb::bson::{self, doc, Document};
use mongodb::options::{ReadConcern, ReadPreference};
use std::future::Future;
use std::time::Duration;

const OUTBOX_DEBTS: &str = "outbox_debts";
const POOL_CLAIM_LEASES: &str = "pool_claim_leases";
const PROVIDER_POSTS: &str = "op_create_provider_posts";
const LINEARIZABLE_READ: Duration = Duration::from_secs(2);

/// The cleanup of one pool claim that an older release recorded without a guard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OlderClaimCleanup {
    pub claim_key: String,
    pub claim_name: String,
    pub pool_id: String,
    pub sandbox_id: String,
    pub is_prepared_refill: bool,
}

/// The claim guard of a Create in rollback with everything the row records about its request.
#[derive(Debug, Clone, PartialEq)]
pub struct V2ClaimGuardRollback {
    pub guard: V2ClaimGuardRecord,
    /// The guard was read from a cleanup debt that is older than the guard itself.
    pub pre_upgrade: bool,
    /// The stored dispatch marker.
    pub marker: Option<Document>,
    /// The journaled form of the same dispatch.
    pub journaled: Document,
    /// The recorded answer of the provider to the claim request.
    pub post: Option<Document>,
}

impl V2ClaimGuardRollback {
    /// What the held row proves about the one claim request.
    // formal: blocked — Compare the stored marker and read the recorded answer. | BSON | Decided by create_progress::cold_allocation_rules::claim_finality. | cold_allocation::a_missing_answer_proves_nothing_alone
    pub fn post_finality(&self) -> ClaimFinality<&str> {
        claim_finality(
            self.marker.as_ref(),
            &self.journaled,
            |stored, journaled| stored == journaled,
            self.pre_upgrade,
            self.post.as_ref().map(|post| ClaimPost {
                refused: post.get_bool("refused").ok(),
                claim_uid: post
                    .get_document("object")
                    .ok()
                    .and_then(|object| object.get_str("uid").ok()),
            }),
        )
    }
}

impl CoreStore {
    /// Qualify the exact cold operation for its first provider dispatch or undispatched rollback.
    // formal: blocked — Read the held row on the path of its phase. | MongoDB driver | Decided by create_progress::cold_allocation_rules::unbound_route and create_progress::cold_allocation_rules::first_send_is_open. | cold_allocation::a_foreign_create_is_refused_before_any_read
    pub async fn confirm_unbound_cold_create(
        &self,
        ctx: &OperationContext,
    ) -> Result<bool, SandboxStoreError> {
        match unbound_route(ctx.lease.phase, ctx.owner_epoch, || {
            cold_allocation_dispatch(ctx).is_ok()
        }) {
            UnboundRoute::Refuse => Ok(false),
            UnboundRoute::Rollback => self.confirm_undispatched_create_rollback(ctx).await,
            UnboundRoute::Executing => Ok(first_send_is_open(
                self.read_unbound_cold_allocation(ctx).await?,
            )),
        }
    }

    /// Enter provider reconciliation for an exact recorded allocation while the executing claim lives.
    // formal: blocked — Read the dispatch of the held row. | MongoDB driver | Decided by create_progress::cold_allocation_rules::send_is_recorded. | cold_allocation::a_foreign_create_is_refused_before_any_read
    pub async fn confirm_recorded_cold_allocation(
        &self,
        ctx: &OperationContext,
    ) -> Result<bool, SandboxStoreError> {
        Ok(send_is_recorded(
            self.read_unbound_cold_allocation(ctx).await?,
        ))
    }

    /// The held row records the journaled dispatch of this Create.
    // formal: blocked — Find the held row with exactly the journaled marker. | MongoDB driver | No choice here. The filter holds the comparison. | cold_allocation::an_unanswered_read_proves_nothing
    pub async fn has_journaled_cold_allocation(
        &self,
        ctx: &OperationContext,
    ) -> Result<bool, SandboxStoreError> {
        let row = self
            .sandboxes()
            .find_one(journaled_create(ctx)?)
            .projection(doc! {"_id": 1})
            .read_concern(ReadConcern::linearizable())
            .max_time(LINEARIZABLE_READ)
            .await
            .map_err(unavailable)?;
        Ok(row.is_some())
    }

    /// The journaled Create in rollback never sent a claim.
    // formal: blocked — Find the untouched row, then the pool claims of its owner. | MongoDB driver and BSON | Decided by create_progress::rules::rollback_window and create_progress::cold_allocation_rules::claim_is_absent. | cold_allocation::an_unanswered_read_proves_nothing
    pub async fn confirm_unsent_journaled_create(
        &self,
        ctx: &OperationContext,
    ) -> Result<bool, SandboxStoreError> {
        if rollback_window(ctx.lease.phase).is_none() {
            return Ok(false);
        }
        let Some(row) = self
            .sandboxes()
            .find_one(unsent_journaled_create(ctx)?)
            .projection(doc! { "_id": 1, "owner": 1 })
            .read_concern(ReadConcern::linearizable())
            .max_time(LINEARIZABLE_READ)
            .await
            .map_err(unavailable)?
        else {
            return Ok(false);
        };
        // Never mistake a pre-upgrade PoolClaimCleanup guard or claim lease for an unsent POST.
        self.pool_claim_is_absent(ctx, stored_owner(&row)?).await
    }

    /// Neither the lease of the claim nor its cleanup debt exists.
    // formal: blocked — Read the lease of the claim first and its debt only without one. | MongoDB driver | Decided by create_progress::cold_allocation_rules::claim_is_absent and create_progress::cold_allocation_rules::debt_origin_is_valid. | cold_allocation::a_debt_names_its_origin
    pub async fn pool_claim_is_absent(
        &self,
        ctx: &OperationContext,
        owner_id: &str,
    ) -> Result<bool, SandboxStoreError> {
        let claim_key = ctx.keys().pool_claim_lease_key();
        let debt_key = v2_claim_debt_key(ctx, owner_id)?;
        let lease_exists = self
            .database()
            .collection::<Document>(POOL_CLAIM_LEASES)
            .find_one(doc! { "_id": claim_key.as_str() })
            .projection(doc! { "_id": 1 })
            .selection_criteria(ReadPreference::Primary.into())
            .read_concern(ReadConcern::majority())
            .await
            .map_err(unavailable)?
            .is_some();
        if lease_exists {
            return Ok(claim_is_absent(true, None));
        }
        let debt_exists = self
            .database()
            .collection::<Document>(OUTBOX_DEBTS)
            .find_one(claim_cleanup(ctx, claim_key.as_str(), &debt_key))
            .projection(doc! { "_id": 1 })
            .selection_criteria(ReadPreference::Primary.into())
            .read_concern(ReadConcern::majority())
            .await
            .map_err(unavailable)?
            .is_some();
        Ok(claim_is_absent(false, Some(debt_exists)))
    }

    /// Read a pre-adoption v2 Claim guard for Phase R rollback (supports both
    /// plain and journaled allocation markers, plus pre-upgrade outbox guards)
    /// together with durable provider send finality.
    // formal: blocked — Read the held row and its current guard, or the older cleanup debt without one. | MongoDB driver, BSON and Serde | Decided by create_progress::cold_allocation_rules::claim_guard_is_read and sandbox_storage::executing_home_recovery::rules::claim_guard_matches. | cold_allocation::a_foreign_create_is_refused_before_any_read
    pub async fn read_v2_claim_guard_for_rollback(
        &self,
        ctx: &OperationContext,
        decode_cleanup: impl FnOnce(&Document) -> Option<OlderClaimCleanup>,
    ) -> Result<Option<V2ClaimGuardRollback>, SandboxStoreError> {
        if !claim_guard_is_read(ctx.lease.op_kind, ctx.lease.phase) {
            return Ok(None);
        }
        let Some(forms) = own_dispatch_forms(ctx)? else {
            return Ok(None);
        };
        let Some(row) = self
            .sandboxes()
            .find_one(guarded_rollback(ctx, &forms)?)
            .projection(doc! {
                "owner": 1,
                V2_CLAIM_GUARD: 1,
                ALLOCATION_DISPATCH: 1,
                "op_create_provider_posts.claim": 1,
            })
            .read_concern(ReadConcern::linearizable())
            .max_time(LINEARIZABLE_READ)
            .await
            .map_err(unavailable)?
        else {
            return Ok(None);
        };
        let current = current_claim_guard(&row, ctx)?;
        let pre_upgrade = current.is_none();
        let guard = match current {
            Some(guard) => Some(guard),
            // Recover an existing pre-upgrade PoolClaimCleanup guard from outbox_debts.
            None => {
                self.recover_pre_upgrade_v2_claim_guard(ctx, stored_owner(&row)?, decode_cleanup)
                    .await?
            }
        };
        let [_, journaled] = forms;
        Ok(guard.map(|guard| V2ClaimGuardRollback {
            guard,
            pre_upgrade,
            marker: row.get_document(ALLOCATION_DISPATCH).ok().cloned(),
            journaled,
            post: row
                .get_document(PROVIDER_POSTS)
                .ok()
                .and_then(|posts| posts.get_document("claim").ok())
                .cloned(),
        }))
    }

    // formal: blocked — Read the older cleanup debt of this Create and take its claim as the guard. | MongoDB driver and BSON | Decided by create_progress::cold_allocation_rules::cleanup_is_own and create_progress::cold_allocation_rules::debt_origin_is_valid. | cold_allocation::an_older_debt_names_this_create
    async fn recover_pre_upgrade_v2_claim_guard(
        &self,
        ctx: &OperationContext,
        owner_id: &str,
        decode_cleanup: impl FnOnce(&Document) -> Option<OlderClaimCleanup>,
    ) -> Result<Option<V2ClaimGuardRecord>, SandboxStoreError> {
        let debt_key = v2_claim_debt_key(ctx, owner_id)?;
        let row = self
            .database()
            .collection::<Document>(OUTBOX_DEBTS)
            .find_one(doc! {
                "_id": &debt_key,
                "kind": CompensationDebtKind::PoolClaimCleanup.as_str(),
                "sandbox_id": ctx.sandbox_id.as_str(),
            })
            .selection_criteria(ReadPreference::Primary.into())
            .read_concern(ReadConcern::majority())
            .await
            .map_err(unavailable)?;
        row.map(|row| older_claim_guard(&row, ctx, debt_key, decode_cleanup))
            .transpose()
    }

    // formal: blocked — Read the marker of the held row without a runtime. | MongoDB driver and BSON | Decided by create_progress::cold_allocation_rules::allocation_is_read and create_progress::cold_allocation_rules::cold_allocation. | cold_allocation::a_foreign_create_is_refused_before_any_read
    async fn read_unbound_cold_allocation(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<ColdAllocation>, SandboxStoreError> {
        if !allocation_is_read(ctx.owner_epoch, ctx.lease.phase) {
            return Ok(None);
        }
        let Some(forms) = own_dispatch_forms(ctx)? else {
            return Ok(None);
        };
        let row = self
            .sandboxes()
            .find_one(unbound_create(ctx)?)
            .projection(doc! { ALLOCATION_DISPATCH: 1 })
            .read_concern(ReadConcern::majority())
            .await
            .map_err(unavailable)?;
        row.map(|row| recorded_dispatch(&row, &forms)).transpose()
    }
}

/// Activate the exact Phase R v2 Claim guard in a single fenced transaction
/// and certify absence ONLY once cleanup is settled AND send finality holds.
///
/// `activate` writes at the given time. `claim_object_name` gives the provider's
/// name of the claim. `notify` wakes the cleanup worker.
// formal: blocked — Activate the cleanup, then judge its evidence against the recorded request. | The caller's MongoDB transaction and the clock | Decided by create_progress::cold_allocation_rules::claim_absence. | cold_allocation::a_settled_cleanup_names_the_claim
pub async fn fence_v2_claim_guard_rollback<F>(
    rollback: &V2ClaimGuardRollback,
    activate: impl FnOnce(i64) -> F,
    claim_object_name: impl FnOnce(&str) -> String,
    notify: impl FnOnce(),
) -> Result<bool, SandboxStoreError>
where
    F: Future<Output = Result<GuardSettlement<String>, SandboxStoreError>>,
{
    let settlement = activate(bson::DateTime::now().timestamp_millis()).await?;
    let absence = claim_absence(settlement, rollback.post_finality(), |evidence: String| {
        let claim = claim_object_name(&rollback.guard.claim_name);
        absent_claim_uid(&evidence, &claim).map(str::to_owned)
    });
    if absence.notify {
        notify();
    }
    Ok(absence.certified)
}

/// The UID in the evidence that this exact claim is gone.
// formal: blocked — Read the text after the fixed words and the name of the claim. | Rust string prefix and format | No choice here. claim_absence judges the UID. | cold_allocation::a_settled_cleanup_names_the_claim
pub fn absent_claim_uid<'a>(evidence: &'a str, claim: &str) -> Option<&'a str> {
    evidence.strip_prefix(&format!("k8s-claim-absent:{claim}:uid:"))
}

/// The held row with exactly the journaled dispatch.
// formal: blocked — Name the held row and compare the whole marker. | BSON | No choice here. | cold_allocation::each_read_names_the_held_row
pub fn journaled_create(ctx: &OperationContext) -> Result<Document, SandboxStoreError> {
    let marker = journaled_cold_allocation_dispatch(ctx)?;
    let phase = operation_phase_filter("provisioning", ctx, ctx.lease.phase, true)?;
    Ok(doc! {"$and": [
        phase,
        {"$expr": {"$eq": [format!("${ALLOCATION_DISPATCH}"), {"$literal": marker}]}},
    ]})
}

/// The held row of a journaled Create that recorded no request, guard, runtime or claim.
// formal: blocked — Name the held row and every field that must be missing. | BSON | No choice here. | cold_allocation::an_unsent_create_recorded_nothing
pub fn unsent_journaled_create(ctx: &OperationContext) -> Result<Document, SandboxStoreError> {
    let marker = journaled_cold_allocation_dispatch(ctx)?;
    let phase = operation_phase_filter("provisioning", ctx, ctx.lease.phase, true)?;
    Ok(doc! { "$and": [
        phase,
        { "$expr": { "$and": [
            { "$eq": [format!("${ALLOCATION_DISPATCH}"), { "$literal": marker }] },
            { "$eq": [{ "$type": format!("${PROVIDER_POSTS}") }, "missing"] },
            { "$eq": [{ "$type": format!("${V2_CLAIM_GUARD}") }, "missing"] },
            { "$eq": [{ "$type": format!("${DETACHED_AUTHORITY}") }, "missing"] },
            { "$in": [{ "$type": "$record.runtime" }, ["missing", "null"]] },
            { "$in": [{ "$type": "$record.lifecycle.home.native_pool.claim" }, ["missing", "null"]] },
        ] } },
    ] })
}

/// The cleanup debt of this claim under its own key or under the key of the claim.
// formal: blocked — Name both places of the debt. | BSON | No choice here. | cold_allocation::a_debt_names_its_origin
pub fn claim_cleanup(ctx: &OperationContext, claim_key: &str, debt_key: &str) -> Document {
    doc! {
        "$or": [
            { "_id": debt_key },
            {
                "sandbox_id": ctx.sandbox_id.as_str(),
                "kind": CompensationDebtKind::PoolClaimCleanup.as_str(),
                "payload.claim_key": claim_key,
            },
        ]
    }
}

/// The held row in rollback with either form of the dispatch and without a detached runtime.
// formal: blocked — Name the held row and both forms. | BSON | No choice here. | cold_allocation::each_read_names_the_held_row
pub fn guarded_rollback(
    ctx: &OperationContext,
    forms: &[Document; 2],
) -> Result<Document, SandboxStoreError> {
    let phase = operation_phase_filter("provisioning", ctx, OpExecPhase::FencingRollback, true)?;
    Ok(doc! { "$and": [
        phase,
        { DETACHED_AUTHORITY: { "$exists": false } },
        { "$expr": { "$in": [format!("${ALLOCATION_DISPATCH}"), { "$literal": forms.as_slice() }] } },
    ] })
}

/// The held row of an executing Create without a runtime.
// formal: blocked — Name the held row. | BSON | No choice here. | cold_allocation::each_read_names_the_held_row
pub fn unbound_create(ctx: &OperationContext) -> Result<Document, SandboxStoreError> {
    let phase = operation_phase_filter("provisioning", ctx, OpExecPhase::Executing, true)?;
    Ok(doc! { "$and": [
        phase,
        { "$expr": { "$in": [{ "$type": "$record.runtime" }, ["missing", "null"]] } },
    ] })
}

/// Both forms of the dispatch. A context that is no cold Create has none.
// formal: blocked — Encode both forms of the own dispatch. | BSON and the Layer 2 store errors | Decided by create_progress::cold_allocation_rules::own_dispatch before the refusal becomes a store error. | cold_allocation::a_damaged_create_is_no_foreign_one
fn own_dispatch_forms(ctx: &OperationContext) -> Result<Option<[Document; 2]>, SandboxStoreError> {
    let own = own_dispatch(cold_dispatch(ctx)).map_err(refused_dispatch)?;
    Ok(own.map(|dispatch| allocation_marker_forms(dispatch).map(render_marker)))
}

/// The dispatch that the held row records.
// formal: blocked — Compare the stored marker with both forms. | BSON | Decided by create_progress::cold_allocation_rules::cold_allocation. | cold_allocation::both_historical_forms_are_recorded
pub fn recorded_dispatch(
    row: &Document,
    [plain, journaled]: &[Document; 2],
) -> Result<ColdAllocation, SandboxStoreError> {
    let stored = match row.get(ALLOCATION_DISPATCH) {
        None => StoredMarker::Missing,
        Some(marker) => match marker.as_document() {
            Some(marker) => StoredMarker::Document(marker),
            None => StoredMarker::Other,
        },
    };
    cold_allocation(stored, plain, journaled, |stored, form| stored == form).map_err(|()| {
        SandboxStoreError::Corrupt("create allocation dispatch identity changed".into())
    })
}

/// The guard that the held row itself records. It must name this Create.
// formal: blocked — Decode the guard and compare it with the operation. | BSON and Serde | Decided by sandbox_storage::executing_home_recovery::rules::claim_guard_matches. | cold_allocation::a_current_guard_names_this_create
pub fn current_claim_guard(
    row: &Document,
    ctx: &OperationContext,
) -> Result<Option<V2ClaimGuardRecord>, SandboxStoreError> {
    let Ok(stored) = row.get_document(V2_CLAIM_GUARD) else {
        return Ok(None);
    };
    let guard: V2ClaimGuardRecord = bson::deserialize_from_document(stored.clone())
        .map_err(|_| corrupt("invalid v2 claim guard record"))?;
    if !guard_matches_operation(&guard, ctx) {
        return Err(corrupt("v2 claim guard disagrees with Create operation"));
    }
    Ok(Some(guard))
}

/// The guard that an older cleanup debt stands for.
// formal: blocked — Decode the payload and compare its claim with the operation. | BSON and the caller's Serde record | Decided by create_progress::cold_allocation_rules::cleanup_is_own. | cold_allocation::an_older_debt_names_this_create
pub fn older_claim_guard(
    row: &Document,
    ctx: &OperationContext,
    debt_key: String,
    decode_cleanup: impl FnOnce(&Document) -> Option<OlderClaimCleanup>,
) -> Result<V2ClaimGuardRecord, SandboxStoreError> {
    let payload = row
        .get_document("payload")
        .map_err(|_| corrupt("pre-upgrade pool claim guard payload missing"))?;
    let cleanup = decode_cleanup(payload)
        .ok_or_else(|| corrupt("invalid pre-upgrade pool claim guard payload"))?;
    if !cleanup_is_own(
        CleanupOwner {
            claim_key: &cleanup.claim_key,
            sandbox_id: &cleanup.sandbox_id,
            is_prepared_refill: cleanup.is_prepared_refill,
        },
        ctx.keys().pool_claim_lease_key().as_str(),
        ctx.sandbox_id.as_str(),
    ) {
        return Err(corrupt(
            "pre-upgrade pool claim guard disagrees with Create operation",
        ));
    }
    Ok(V2ClaimGuardRecord {
        debt_key,
        claim_key: cleanup.claim_key,
        claim_name: cleanup.claim_name,
        pool_id: cleanup.pool_id,
        op_id: ctx.lease.op_id.clone(),
        origin_fence: ctx.lease.originating_fence(),
        runtime_generation: ctx.runtime_generation,
    })
}

/// The key of the cleanup debt that this Create may owe for its claim.
// formal: blocked — Derive the key from the Sandbox, the operation and its first fence. | Derived key library | Decided by create_progress::cold_allocation_rules::debt_origin_is_valid. | cold_allocation::a_debt_names_its_origin
pub fn v2_claim_debt_key(
    ctx: &OperationContext,
    owner_id: &str,
) -> Result<String, SandboxStoreError> {
    let origin_fence = ctx.lease.originating_fence();
    if !debt_origin_is_valid(owner_id, &ctx.lease.op_id, origin_fence) {
        return Err(corrupt("invalid v2 claim debt origin"));
    }
    Ok(
        DeterministicKeyTree::new(ctx.sandbox_id.as_str(), &ctx.lease.op_id, origin_fence)
            .compensation_debt_key(CompensationDebtKind::PoolClaimCleanup),
    )
}

#[doc(hidden)]
// formal: blocked — Read the owner of the held row. | BSON | No choice here. A row without an owner is corrupt. | cold_allocation::a_row_without_an_owner_is_corrupt
pub fn stored_owner(row: &Document) -> Result<&str, SandboxStoreError> {
    row.get_str("owner")
        .map_err(|_| corrupt("sandbox owner missing"))
}

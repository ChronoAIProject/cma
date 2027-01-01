//! Find the members whose process has ended, and the credentials they requested and lost.

use super::launch_repair_receipt::GuardRead;
use super::operation_claim_rules::{named_member, LostIssuance};
use super::operation_claims::ClaimStore;
use super::operation_phase::{RollbackMarker, SandboxPhases};
use super::operation_phase_rules::fence_refusal;
use super::operator_retirement::credential_owner;
use super::phase_write::unavailable;
use super::{corrupt, fence_out_of_range, ApplyError};
use crate::agent_commands::records::integer;
use crate::guarded::check_fence;
use crate::home_backups::codec_rules::home_backup_signed_counter;
use crate::CoreStore;
use cma_operation_runner::fenced_timeout::{Confirmed, OperationContext, RollbackCause};
/// The debt records of the shared domain.
pub use cma_sandbox_domain::outbox_debt as recorded;
use cma_service_migrations::atomic_lifecycle::{debt_key, OUTBOX_DEBTS};
use futures_util::future::BoxFuture;
use futures_util::TryStreamExt as _;
use layer2_core::agent_ownership::WorkScope;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use layer2_core::{
    sandbox_shard_id, CompensationDebtKind, DeterministicKeyTree, SandboxId, SubjectId,
};
use mongodb::bson::{deserialize_from_document, doc, serialize_to_document, Bson, Document};
use mongodb::options::{ReadConcern, ReadPreference};
use mongodb::{ClientSession, Database};

use recorded::{CredentialTarget, DebtResource, GuardRef, Origin, PreparedMintIdentity};

#[doc(hidden)]
pub mod rules;
pub use rules::MintState;
use rules::{
    debt_settles_mint, first_credential_is_open, guard_waits_for_mint, issuer_held_the_operation,
    mint_records_agree, no_credential_was_stored, sandbox_names_guard, settlement_is_complete,
    unanswered_mint, DebtIdentity, DebtSettlement, FirstCredential, LostMint, MintDebt, MintGuard,
    MintIssuer, SettledWork,
};

/// A stored issuance, as far as the loss of its answer depends on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MintIntent {
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    pub operation_id: String,
    pub generation: u64,
    /// Missing when an old worker did not record its request.
    pub prepared: Option<PreparedMintIdentity>,
    pub holder: String,
    pub fence: u64,
    pub state: MintState,
}

/// The records of the credential and debt owners that a lost issuance is compared with.
pub struct MintRecords<S> {
    /// The collections of the issuances and of the stored credentials.
    pub issuances: &'static str,
    pub credentials: &'static str,
    pub credential_id: fn(&SandboxId, u64) -> String,
    /// Read an issuance. A damaged one proves nothing.
    pub issuance: fn(Document) -> Option<MintIntent>,
    pub guard: for<'a> fn(&'a S, &'a mut ClientSession, GuardRef) -> BoxFuture<'a, GuardRead>,
}

impl CoreStore {
    /// Query the exact foreign owners of active candidate operations in `scope`
    /// and return those durably marked terminated in the member collection.
    // formal: blocked — List the named foreign holders of live operations, then keep those whose member row proves the end. | MongoDB driver and BSON | An empty list has nobody to look up. Decided by sandbox_transactions::operation_claim_rules::named_member. | takeover_guards::an_unanswered_member_read_ends_the_lookup
    pub async fn terminated_candidate_owners(
        &self,
        members: &str,
        scope: &WorkScope<'_>,
        now_ms: i64,
    ) -> Result<Vec<String>, SandboxStoreError> {
        if scope.buckets.is_empty() {
            return Ok(Vec::new());
        }
        let buckets: Vec<i32> = scope.buckets.iter().copied().map(i32::from).collect();
        let owners = self
            .sandboxes()
            .distinct(
                "op_lease.owner_member",
                doc! {
                    "shard_id": { "$in": buckets },
                    "status": { "$in": ["provisioning", "pausing", "reviving", "rotating"] },
                    "op_lease.phase": { "$in": ["executing", "fencing_rollback"] },
                    "op_lease.owner_member": { "$ne": scope.member_instance_id },
                    "op_lease.lease_until_ms": { "$gt": now_ms },
                },
            )
            .await
            .map_err(unavailable)?;
        let foreign: Vec<&str> = owners
            .iter()
            .filter_map(Bson::as_str)
            .filter_map(named_member)
            .collect();
        if foreign.is_empty() {
            return Ok(Vec::new());
        }
        let rows: Vec<Document> = self
            .database()
            .collection::<Document>(members)
            .find(doc! {
                "_id": { "$in": foreign },
                "terminated_by_incarnation": { "$type": "string", "$ne": "" },
                "$expr": { "$lte": ["$expires_at", "$$NOW"] },
            })
            .projection(doc! { "_id": 1 })
            .selection_criteria(ReadPreference::Primary.into())
            .read_concern(ReadConcern::majority())
            .await
            .map_err(unavailable)?
            .try_collect()
            .await
            .map_err(unavailable)?;
        Ok(rows
            .into_iter()
            .filter_map(|row| row.get_str("_id").ok().map(str::to_owned))
            .collect())
    }
}

impl<S: ClaimStore> SandboxPhases<'_, S> {
    /// Write the rollback marker when the stored records prove a lost dispatch.
    // formal: blocked — Read the fence, Sandbox, issuance, guard and credential on one session, and stop at the first that does not prove the loss. | MongoDB driver, BSON and async trait | Decided by sandbox_transactions::operation_phase_rules::fence_refusal, sandbox_transactions::takeover_guards::rules::first_credential_is_open, sandbox_transactions::takeover_guards::rules::unanswered_mint, sandbox_transactions::takeover_guards::rules::sandbox_names_guard, sandbox_transactions::takeover_guards::rules::guard_waits_for_mint, sandbox_transactions::takeover_guards::rules::issuer_held_the_operation, sandbox_transactions::takeover_guards::rules::mint_records_agree and sandbox_transactions::takeover_guards::rules::no_credential_was_stored. | takeover_guards::an_unanswered_fence_writes_no_marker
    pub(super) async fn rollback_lost_issuance(
        &self,
        ctx: &OperationContext,
        session: &mut ClientSession,
        lost: LostIssuance,
    ) -> Result<Confirmed<RollbackMarker>, ApplyError> {
        let core = self.store.core();
        let sandboxes = core.sandboxes();
        let fence = check_fence(&sandboxes, session, ctx.resource_id(), ctx.lease.op_fence).await?;
        if let Some(refused) = fence_refusal(fence) {
            return Ok(refused);
        }
        let ready = self
            .filters(ctx, OpExecPhase::Executing, true)
            .map_err(ApplyError::Domain)?;
        let Some(row) = sandboxes
            .find_one(ready.clone())
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
        else {
            return Ok(Confirmed::Superseded);
        };
        let Ok(sandbox) = S::read_sandbox(&row) else {
            return Ok(Confirmed::Superseded);
        };
        if !first_key_is_open(ctx, &sandbox) {
            return Ok(Confirmed::Superseded);
        }
        let database = core.database();
        let Some(intent) = database
            .collection::<Document>(S::MINTS.issuances)
            .find_one(doc! { "_id": ctx.sandbox_id.as_str() })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .and_then(S::MINTS.issuance)
        else {
            return Ok(Confirmed::Superseded);
        };
        let Some(request) = lost_request(ctx, &sandbox, &intent, lost) else {
            return Ok(Confirmed::Superseded);
        };
        // Match the exact Create mint guard recorded on the parent and outbox.
        let guard = create_guard(&ctx.lease, &sandbox);
        if !sandbox_names_guard(row.get_str("mint_dispatch_guard_key").ok(), &guard.debt_key) {
            return Ok(Confirmed::Superseded);
        }
        let guard = match (S::MINTS.guard)(self.store, &mut *session, guard).await {
            GuardRead::Stored(row) => row,
            GuardRead::Driver(error) => return Err(ApplyError::Driver(error)),
            GuardRead::Refused => return Ok(Confirmed::Superseded),
        };
        if !mint_records_agree(guard_keeps_request(&guard, request), || {
            holder_reserved(ctx, &guard, &intent, lost)
        }) {
            return Ok(Confirmed::Superseded);
        }
        let credential = database
            .collection::<Document>(S::MINTS.credentials)
            .find_one(doc! { "_id": (S::MINTS.credential_id)(&ctx.sandbox_id, 1) })
            .projection(doc! { "_id": 1 })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        if !no_credential_was_stored(credential.as_ref()) {
            return Ok(Confirmed::Superseded);
        }
        self.write_rollback_marker(ctx, session, ready, RollbackCause::EffectRefused, None)
            .await
    }
}

/// Whether this Sandbox still waits for its first own key.
// formal: core — Compare the claimed Sandbox and its stored credential. | Layer 2 Sandbox | Project the exact credential fields. | sandbox_transactions::takeover_guards::rules::first_credential_is_open
#[doc(hidden)]
pub fn first_key_is_open(ctx: &OperationContext, sandbox: &Sandbox) -> bool {
    let credential = &sandbox.credential;
    first_credential_is_open(&FirstCredential {
        sandbox: sandbox.id.as_str(),
        claimed_sandbox: ctx.sandbox_id.as_str(),
        owner: credential_owner(&credential.source),
        generation: credential.key_generation,
        current: credential.current.as_ref(),
        pending: credential.pending.as_ref(),
    })
}

/// The recorded request of an issuance that nobody has answered.
// formal: core — Compare the stored issuance with the operation that derives it. | Operation context and Sandbox | Derive the operation of the issuance from the key library. | sandbox_transactions::takeover_guards::rules::unanswered_mint
#[doc(hidden)]
pub fn lost_request<'a>(
    ctx: &'a OperationContext,
    sandbox: &'a Sandbox,
    intent: &'a MintIntent,
    lost: LostIssuance,
) -> Option<(&'a str, &'a str)> {
    let operation = ctx.keys().credential_issuance_key();
    unanswered_mint(&LostMint {
        sandbox: ctx.sandbox_id.as_str(),
        issued_sandbox: intent.sandbox_id.as_str(),
        owner: sandbox.owner.as_str(),
        issued_owner: intent.owner.as_str(),
        operation: operation.as_str(),
        issued_operation: &intent.operation_id,
        generation: intent.generation,
        state: intent.state,
        prepared: intent.prepared.as_ref().map(request_texts),
        holder: &intent.holder,
        issued_fence: intent.fence,
        admitted_fence: ctx.lease.originating_fence(),
        claimed_fence: ctx.lease.op_fence,
        member: &ctx.lease.owner_member,
        lost,
    })
}

// formal: no decision — Name the two texts of a request.
fn request_texts(prepared: &PreparedMintIdentity) -> (&str, &str) {
    (&prepared.provider_identity, &prepared.request_digest)
}

/// The guard that an operation of this Sandbox places before its first issuance.
// formal: no decision — Name the guard by the operation, its admission fence and its current fence.
#[doc(hidden)]
pub fn create_guard(lease: &ActiveOpLease, sandbox: &Sandbox) -> GuardRef {
    let keys = lease.effect_keys(sandbox.id.as_str());
    GuardRef {
        debt_key: keys.compensation_debt_key(CompensationDebtKind::CredentialRevoke),
        mint_key: keys.credential_issuance_key(),
        origin: Origin {
            resource: DebtResource::Sandbox(sandbox.id.clone()),
            sandbox_id: sandbox.id.clone(),
            owner_id: sandbox.owner.clone(),
            op_id: lease.op_id.clone(),
            op_fence: lease.originating_fence(),
            write_fence: lease.op_fence,
        },
    }
}

/// Whether the guard still waits for this request.
// formal: core — Compare the status, resolution and request of the stored guard. | BSON | A damaged request is no request. | sandbox_transactions::takeover_guards::rules::guard_waits_for_mint
#[doc(hidden)]
pub fn guard_keeps_request(guard: &Document, requested: (&str, &str)) -> bool {
    let prepared: Option<PreparedMintIdentity> = guard
        .get_document("prepared")
        .ok()
        .and_then(|prepared| deserialize_from_document(prepared.clone()).ok());
    guard_waits_for_mint(&MintGuard {
        status: guard.get_str("status").ok(),
        resolved: guard.contains_key("guard_resolution"),
        prepared: prepared.as_ref().map(request_texts),
        requested,
    })
}

/// Whether the holder of the issuance reserved the guard within this operation.
// formal: core — Compare the stored member and fence of the reservation. | BSON | Only a stored 64-bit integer is a fence. | sandbox_transactions::takeover_guards::rules::issuer_held_the_operation
#[doc(hidden)]
pub fn holder_reserved(
    ctx: &OperationContext,
    guard: &Document,
    intent: &MintIntent,
    lost: LostIssuance,
) -> bool {
    issuer_held_the_operation(&MintIssuer {
        issuer: guard.get_str("mint_issuing_member").ok(),
        fence: guard.get_i64("mint_issuing_fence").ok(),
        holder: &intent.holder,
        admitted_fence: ctx.lease.originating_fence(),
        claimed_fence: ctx.lease.op_fence,
        member: &ctx.lease.owner_member,
        lost,
    })
}

/// The debt that settles one unpublished issuance.
#[doc(hidden)]
pub struct ExpectedDebt {
    pub key: String,
    fence: i64,
    payload: Document,
}

/// Name the debt of a recorded request.
// formal: core — Refuse a fence outside the stored range, then derive the key and the payload. | home_backups::codec_rules::home_backup_signed_counter
#[doc(hidden)]
pub fn expected_debt(
    intent: &MintIntent,
    prepared: &PreparedMintIdentity,
) -> Result<ExpectedDebt, ApplyError> {
    let fence = home_backup_signed_counter(intent.fence, fence_out_of_range)?;
    let target = serialize_to_document(&CredentialTarget::Mint {
        mint_op_id: intent.operation_id.clone(),
        provider_identity: prepared.provider_identity.clone(),
        request_digest: prepared.request_digest.clone(),
    })
    .map_err(corrupt)?;
    Ok(ExpectedDebt {
        key: debt_key(
            intent.sandbox_id.as_str(),
            CompensationDebtKind::CredentialRevoke.as_str(),
            intent.fence,
        ),
        fence,
        payload: doc! { "targets": [target] },
    })
}

/// Confirm the singleton compensation row for an unpublished Revive mint.
/// The caller retains the successor Sandbox write in this same session.
// formal: blocked — Read the one debt of the recorded request, then judge it. | MongoDB driver and BSON | An issuance without a recorded request has no debt to read. Decided by sandbox_transactions::takeover_guards::rules::debt_settles_mint, sandbox_transactions::takeover_guards::rules::settlement_is_complete and sandbox_transactions::takeover_guards::rules::mint_records_agree. | takeover_guards::an_unanswered_debt_read_settles_nothing
pub async fn settled_revive_mint(
    database: &Database,
    session: &mut ClientSession,
    intent: &MintIntent,
) -> Result<bool, ApplyError> {
    let Some(prepared) = &intent.prepared else {
        return Ok(false);
    };
    let debt = expected_debt(intent, prepared)?;
    let Some(row) = database
        .collection::<Document>(OUTBOX_DEBTS)
        .find_one(doc! { "_id": &debt.key })
        .session(session)
        .await
        .map_err(ApplyError::Driver)?
    else {
        return Ok(false);
    };
    Ok(mint_records_agree(
        debt_answers(&row, intent, &debt),
        || work_is_settled(&row, intent),
    ))
}

/// Whether the row is the settled debt of this issuance.
// formal: core — Compare every stored field of the debt. | BSON | Compare the whole payload and the stored guard once each. | sandbox_transactions::takeover_guards::rules::debt_settles_mint
#[doc(hidden)]
pub fn debt_answers(row: &Document, intent: &MintIntent, debt: &ExpectedDebt) -> bool {
    let sandbox = intent.sandbox_id.as_str();
    debt_settles_mint(
        &DebtIdentity {
            id: row.get_str("_id").ok(),
            debt_key: row.get_str("debt_key").ok(),
            kind: row.get_str("kind").ok(),
            sandbox: row.get_str("sandbox_id").ok(),
            resource_kind: row.get_str("resource_kind").ok(),
            resource: row.get_str("resource_id").ok(),
            owner: row.get_str("owner_id").ok(),
            status: row.get_str("status").ok(),
            fence: row.get("op_fence").and_then(integer),
            shard: row.get("shard_id").and_then(integer),
            payload: row.get_document("payload").ok(),
            source_guard: row.get("source_guard"),
            has_resolution: row.contains_key("guard_resolution"),
            has_prepared: row.contains_key("prepared"),
            has_successor: row.contains_key("retirement_successor"),
            has_claim: row.contains_key("claim"),
        },
        &MintDebt {
            key: &debt.key,
            sandbox,
            owner: intent.owner.as_str(),
            fence: debt.fence,
            shard: i64::from(sandbox_shard_id(sandbox)),
            payload: &debt.payload,
            source_guard: &Bson::Null,
        },
        |stored, expected| stored == expected,
        |stored, expected| stored == expected,
    )
}

/// Whether the work of this debt has a complete settlement.
// formal: core — Derive the issuance of the stored operation and compare the settlement. | BSON and key library | Only a stored 64-bit integer dates the settlement. | sandbox_transactions::takeover_guards::rules::settlement_is_complete
#[doc(hidden)]
pub fn work_is_settled(row: &Document, intent: &MintIntent) -> bool {
    let operation = row.get_str("op_id").ok();
    let derived = DeterministicKeyTree::new(
        intent.sandbox_id.as_str(),
        operation.unwrap_or_default(),
        intent.fence,
    )
    .credential_issuance_key();
    settlement_is_complete(&SettledWork {
        operation,
        derived: derived.as_str(),
        issued: &intent.operation_id,
        attempts: row.get("attempts").and_then(integer),
        created_at_ms: row.get("created_at_ms").and_then(integer),
        next_attempt_at_ms: row.get("next_attempt_at_ms").and_then(integer),
        settlement: row
            .get_document("settlement")
            .ok()
            .map(|settlement| DebtSettlement {
                fields: settlement.len(),
                at_ms: settlement.get_i64("at_ms").ok(),
                evidence: settlement
                    .get_str("evidence_id")
                    .ok()
                    .map(|evidence| (evidence.trim(), evidence.len())),
            }),
    })
}

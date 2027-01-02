//! Takeover guard verification and candidate-owner termination lookup.

use super::*;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext, RollbackCause};
use crate::sandbox::{IssuanceIdentity, IssuanceState};
use crate::store::outbox_debts::{DebtResource, GuardRef, Origin, PreparedMintIdentity};
use crate::store::sandbox_transactions::sandbox_save::operation_phase::{
    unavailable, value, MongoSandboxPhases, RollbackMarker,
};
use cma_am_mongo_primitives::guarded::{check_fence, FenceCheck};
use cma_core_store::sandbox_transactions::candidate_owner_rules::{ended_members, foreign_holders};
use cma_core_store::sandbox_transactions::operation_claim_rules::{named_member, LostIssuance};
use futures_util::TryStreamExt as _;
use layer2_core::agent_ownership::WorkScope;
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::CompensationDebtKind;
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::options::{ReadConcern, ReadPreference};

use super::super::super::atomic_retire::guard_error;

impl MongoSandboxPhases<'_> {
    /// Query the exact foreign owners of active candidate operations in `scope`
    /// and return those durably marked terminated in `cma_agent_manager_members`.
    // formal: blocked — Read the other holders of live operations in this scope, then the ones of them that have ended. | MongoDB driver | Decided by cma_core_store::sandbox_transactions::candidate_owner_rules::foreign_holders, cma_core_store::sandbox_transactions::operation_claim_rules::named_member and cma_core_store::sandbox_transactions::candidate_owner_rules::ended_members. | store::retained_reopen::mongo_tests::only_an_ended_or_absent_holder_gives_a_live_operation_away
    pub(in crate::store) async fn terminated_candidate_owners(
        store: &MongoSandboxStore,
        scope: &WorkScope<'_>,
        now_ms: i64,
    ) -> Result<Vec<String>, SandboxStoreError> {
        let holders = foreign_holders(scope.buckets, scope.member_instance_id, now_ms);
        let Some(holders) = holders else {
            return Ok(Vec::new());
        };
        let shards: Vec<i32> = holders.shards.iter().copied().map(i32::from).collect();
        let owners = store
            .sandboxes
            .distinct(
                "op_lease.owner_member",
                doc! {
                    "shard_id": { "$in": shards },
                    "status": { "$in": value(&holders.statuses)? },
                    "op_lease.phase": { "$in": value(&holders.phases)? },
                    "op_lease.owner_member": { "$ne": holders.not_member },
                    "op_lease.lease_until_ms": { "$gt": holders.live_after_ms },
                },
            )
            .await
            .map_err(unavailable)?;
        let foreign: Vec<String> = owners
            .into_iter()
            .filter_map(|value| match value {
                Bson::String(member) => named_member(&member).is_some().then_some(member),
                _ => None,
            })
            .collect();
        let Some(ended) = ended_members(&foreign) else {
            return Ok(Vec::new());
        };
        let rows: Vec<Document> = members(store)
            .find(doc! {
                "_id": { "$in": ended.members },
                ended.ended_by: { "$type": ended.text_type, "$ne": "" },
                "$expr": { "$lte": [format!("${}", ended.expired), "$$NOW"] },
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

    pub(super) async fn apply_lost_create_issuance_rollback(
        &self,
        ctx: &OperationContext,
        session: &mut mongodb::ClientSession,
        lost: LostIssuance,
    ) -> Result<Confirmed<RollbackMarker>, ApplyError> {
        match check_fence(
            &self.store.sandboxes,
            session,
            ctx.resource_id(),
            ctx.lease.op_fence,
        )
        .await
        .map_err(guard_error)?
        {
            FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
            FenceCheck::Superseded => return Ok(Confirmed::Superseded),
            FenceCheck::Current => {}
        }
        let ready = self
            .filters(ctx, OpExecPhase::Executing, true)
            .map_err(ApplyError::Domain)?;
        let Some(sandbox_row) = self
            .store
            .sandboxes
            .find_one(ready.clone())
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
        else {
            return Ok(Confirmed::Superseded);
        };
        let Ok(sandbox) = crate::store::sandboxes::read_sandbox(&sandbox_row) else {
            return Ok(Confirmed::Superseded);
        };
        if sandbox.id != ctx.sandbox_id
            || !sandbox.credential.source.is_managed()
            || sandbox.credential.next_generation() != Some(1)
            || sandbox.credential.current.is_some()
            || sandbox.credential.pending.is_some()
        {
            return Ok(Confirmed::Superseded);
        }
        let db = self
            .store
            .client
            .database(&self.store.sandboxes.namespace().db);
        let intents =
            db.collection::<Document>(crate::store::sandbox_credentials::issuance::COLLECTION);
        let Some(intent_row) = intents
            .find_one(doc! { "_id": ctx.sandbox_id.as_str() })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
        else {
            return Ok(Confirmed::Superseded);
        };
        let Ok(intent) = crate::store::sandbox_credentials::issuance_record::decode(intent_row)
        else {
            return Ok(Confirmed::Superseded);
        };
        let expected_op_id = ctx.keys().credential_issuance_key();
        if intent.sandbox_id != ctx.sandbox_id
            || intent.owner != sandbox.owner
            || intent.operation_id != expected_op_id.as_str()
            || intent.generation != 1
            || intent.original_fence != ctx.lease.originating_fence()
            || intent.original_holder.is_empty()
            || intent.state != IssuanceState::Unknown
            || (lost == LostIssuance::Predecessor
                && (ctx.lease.op_fence <= intent.original_fence
                    || intent.original_holder == ctx.lease.owner_member))
        {
            return Ok(Confirmed::Superseded);
        }
        let IssuanceIdentity::Prepared {
            provider_identity,
            request_digest,
        } = &intent.identity
        else {
            return Ok(Confirmed::Superseded);
        };
        // Match the exact Create mint guard recorded on the parent and outbox.
        let origin = Origin {
            resource: DebtResource::Sandbox(ctx.sandbox_id.clone()),
            sandbox_id: ctx.sandbox_id.clone(),
            owner_id: sandbox.owner.clone(),
            op_id: ctx.lease.op_id.clone(),
            op_fence: ctx.lease.originating_fence(),
            write_fence: ctx.lease.op_fence,
        };
        let guard = GuardRef {
            debt_key: origin.debt_key(CompensationDebtKind::CredentialRevoke),
            mint_key: expected_op_id,
            origin,
        };
        if sandbox_row.get_str("mint_dispatch_guard_key").ok() != Some(guard.debt_key.as_str()) {
            return Ok(Confirmed::Superseded);
        }
        let guard_row = match self.store.outbox_debts().read_guard(session, &guard).await {
            Ok(row) => row,
            Err(crate::store::outbox_debts::WriterError::Mongo(error)) => {
                return Err(ApplyError::Driver(error));
            }
            Err(_) => return Ok(Confirmed::Superseded),
        };
        if guard_row.get_str("status").ok() != Some("guard_pending")
            || guard_row.contains_key("guard_resolution")
        {
            return Ok(Confirmed::Superseded);
        }
        let Ok(prepared_doc) = guard_row.get_document("prepared") else {
            return Ok(Confirmed::Superseded);
        };
        let Ok(prepared): Result<PreparedMintIdentity, _> =
            bson::deserialize_from_document(prepared_doc.clone())
        else {
            return Ok(Confirmed::Superseded);
        };
        if prepared.provider_identity != *provider_identity
            || prepared.request_digest != *request_digest
        {
            return Ok(Confirmed::Superseded);
        }
        // Prove the credential issuer held the write fence within this
        // operation's fenced ownership lineage when reserving the mint guard.
        let Ok(issuing_member) = guard_row.get_str("mint_issuing_member") else {
            return Ok(Confirmed::Superseded);
        };
        let Some(issuing_fence) = guard_row
            .get_i64("mint_issuing_fence")
            .ok()
            .and_then(|value| u64::try_from(value).ok())
        else {
            return Ok(Confirmed::Superseded);
        };
        if issuing_member.is_empty()
            || issuing_member != intent.original_holder
            || issuing_fence < ctx.lease.originating_fence()
            || issuing_fence > ctx.lease.op_fence
            || (lost == LostIssuance::Predecessor
                && (issuing_member == ctx.lease.owner_member
                    || issuing_fence == ctx.lease.op_fence))
        {
            return Ok(Confirmed::Superseded);
        }
        let creds =
            db.collection::<Document>(crate::store::sandbox_credentials::SANDBOX_CREDENTIALS);
        let cred_id = crate::store::sandbox_credentials::credential_id(&ctx.sandbox_id, 1);
        if creds
            .find_one(doc! { "_id": cred_id })
            .projection(doc! { "_id": 1 })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .is_some()
        {
            return Ok(Confirmed::Superseded);
        }
        self.write_rollback_marker(ctx, session, ready, RollbackCause::EffectRefused, None)
            .await
    }
}

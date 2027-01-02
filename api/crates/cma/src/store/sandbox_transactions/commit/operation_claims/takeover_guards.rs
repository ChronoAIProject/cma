//! Takeover guard verification and candidate-owner termination lookup.

use super::*;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext, RollbackCause};
use crate::sandbox::{CredentialIssuance, IssuanceIdentity, IssuanceState};
use crate::store::outbox_debts::{
    DebtResource, GuardRef, Origin, PreparedMintIdentity, WriterError,
};
use crate::store::sandbox_transactions::sandbox_save::operation_phase::{
    unavailable, value, MongoSandboxPhases, RollbackMarker,
};
use cma_am_mongo_primitives::guarded::check_fence;
use cma_core_store::legacy_sandbox::rules::ordinary_decoded_row;
use cma_core_store::sandbox_transactions::candidate_owner_rules::{ended_members, foreign_holders};
use cma_core_store::sandbox_transactions::lost_create_rules::{
    guard_read, lost_create_guard, lost_create_intent, lost_create_issuer, lost_create_parent,
    lost_create_pending, lost_create_unissued, GuardRead, GuardReadError, LostCreate,
    LostCreateParent, LostIntent,
};
use cma_core_store::sandbox_transactions::operation_claim_rules::{named_member, LostIssuance};
use cma_core_store::sandbox_transactions::operation_phase_rules::fence_refusal;
use futures_util::TryStreamExt as _;
use layer2_core::agent_ownership::WorkScope;
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::Sandbox;
use layer2_core::CompensationDebtKind;
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::options::{ReadConcern, ReadPreference};

use super::super::super::atomic_retire::guard_error;

impl MongoSandboxPhases<'_> {
    /// Query the exact foreign owners of active candidate operations in `scope`
    /// and return those durably marked terminated in `cma_agent_manager_members`.
    // formal: blocked — Read the other holders of live operations in this scope, then the ones of them that have ended. | MongoDB driver | Decided by cma_core_store::sandbox_transactions::candidate_owner_rules::foreign_holders, cma_core_store::sandbox_transactions::operation_claim_rules::named_member, cma_core_store::legacy_sandbox::rules::ordinary_decoded_row and cma_core_store::sandbox_transactions::candidate_owner_rules::ended_members. | store::retained_reopen::mongo_tests::only_an_ended_or_absent_holder_gives_a_live_operation_away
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
            .filter_map(|row| ordinary_decoded_row(row.get_str("_id")).map(str::to_owned))
            .collect())
    }

    // formal: blocked — Read the fence, the Sandbox, the recorded request, its mint guard and the stored credential, then write the rollback marker. | MongoDB driver | Decided by cma_core_store::sandbox_transactions::operation_phase_rules::fence_refusal, cma_core_store::legacy_sandbox::rules::ordinary_decoded_row, cma_core_store::sandbox_transactions::lost_create_rules::lost_create_parent, cma_core_store::sandbox_transactions::lost_create_rules::lost_create_intent, cma_core_store::sandbox_transactions::lost_create_rules::lost_create_guard, cma_core_store::sandbox_transactions::lost_create_rules::guard_read, cma_core_store::sandbox_transactions::lost_create_rules::lost_create_pending, cma_core_store::sandbox_transactions::lost_create_rules::lost_create_issuer and cma_core_store::sandbox_transactions::lost_create_rules::lost_create_unissued. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::authority_tests::credential_tests::lost_dispatch::successor_ends_a_create_whose_predecessor_lost_the_result
    pub(super) async fn apply_lost_create_issuance_rollback(
        &self,
        ctx: &OperationContext,
        session: &mut mongodb::ClientSession,
        lost: LostIssuance,
    ) -> Result<Confirmed<RollbackMarker>, ApplyError> {
        let fence = check_fence(
            &self.store.sandboxes,
            session,
            ctx.resource_id(),
            ctx.lease.op_fence,
        )
        .await
        .map_err(guard_error)?;
        if let Some(refused) = fence_refusal(fence) {
            return Ok(refused);
        }
        let ready = self
            .filters(ctx, OpExecPhase::Executing, true)
            .map_err(ApplyError::Domain)?;
        let parent = self
            .store
            .sandboxes
            .find_one(ready.clone())
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .and_then(readable_parent);
        let parent = parent.as_ref().map(|read| (parent_facts(&read.1), read));
        let Some((sandbox_row, sandbox)) = lost_create_parent(ctx.sandbox_id.as_str(), parent)
        else {
            return Ok(Confirmed::Superseded);
        };
        let db = self
            .store
            .client
            .database(&self.store.sandboxes.namespace().db);
        let intents =
            db.collection::<Document>(crate::store::sandbox_credentials::issuance::COLLECTION);
        let intent = intents
            .find_one(doc! { "_id": ctx.sandbox_id.as_str() })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .and_then(|row| {
                ordinary_decoded_row(crate::store::sandbox_credentials::issuance_record::decode(
                    row,
                ))
            });
        let expected_op_id = ctx.keys().credential_issuance_key();
        let create = LostCreate {
            sandbox: ctx.sandbox_id.as_str(),
            owner: sandbox.owner.as_str(),
            request_key: expected_op_id.as_str(),
            member: &ctx.lease.owner_member,
            origin_fence: ctx.lease.originating_fence(),
            fence: ctx.lease.op_fence,
            lost,
        };
        let Some(request) = lost_create_intent(create, intent.as_ref().map(intent_facts)) else {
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
            mint_key: expected_op_id.clone(),
            origin,
        };
        let recorded = ordinary_decoded_row(sandbox_row.get_str("mint_dispatch_guard_key"));
        if !lost_create_guard(guard.debt_key.as_str(), recorded) {
            return Ok(Confirmed::Superseded);
        }
        let read = self.store.outbox_debts().read_guard(session, &guard).await;
        let guard_row = match guard_read(read.map_err(guard_read_error)) {
            GuardRead::Row(row) => row,
            GuardRead::Driver(error) => return Err(ApplyError::Driver(error)),
            GuardRead::Superseded => return Ok(Confirmed::Superseded),
        };
        let prepared = ordinary_decoded_row(guard_row.get_document("prepared")).and_then(|row| {
            ordinary_decoded_row(bson::deserialize_from_document::<PreparedMintIdentity>(
                row.clone(),
            ))
        });
        let prepared = prepared.as_ref().map(|prepared| {
            let PreparedMintIdentity {
                provider_identity,
                request_digest,
            } = prepared;
            (provider_identity.as_str(), request_digest.as_str())
        });
        if !lost_create_pending(
            ordinary_decoded_row(guard_row.get_str("status")),
            guard_row.contains_key("guard_resolution"),
            prepared,
            request,
        ) {
            return Ok(Confirmed::Superseded);
        }
        // Prove the credential issuer held the write fence within this
        // operation's fenced ownership lineage when reserving the mint guard.
        if !lost_create_issuer(
            create,
            request,
            ordinary_decoded_row(guard_row.get_str("mint_issuing_member")),
            ordinary_decoded_row(guard_row.get_i64("mint_issuing_fence")),
        ) {
            return Ok(Confirmed::Superseded);
        }
        let creds =
            db.collection::<Document>(crate::store::sandbox_credentials::SANDBOX_CREDENTIALS);
        let cred_id = crate::store::sandbox_credentials::credential_id(&ctx.sandbox_id, 1);
        let stored = creds
            .find_one(doc! { "_id": cred_id })
            .projection(doc! { "_id": 1 })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .is_some();
        if !lost_create_unissued(stored) {
            return Ok(Confirmed::Superseded);
        }
        self.write_rollback_marker(ctx, session, ready, RollbackCause::EffectRefused, None)
            .await
    }
}

// formal: no decision — A Sandbox row that cannot be read passes through as no row. | BSON Document and Sandbox record | Decided by cma_core_store::legacy_sandbox::rules::ordinary_decoded_row and cma_core_store::sandbox_transactions::lost_create_rules::lost_create_parent, which refuses both alike.
fn readable_parent(row: Document) -> Option<(Document, Sandbox)> {
    let sandbox = ordinary_decoded_row(crate::store::sandboxes::read_sandbox(&row))?;
    Some((row, sandbox))
}

// formal: no decision — Borrow the credential columns of the Sandbox. | Sandbox record | Every field goes unchanged to cma_core_store::sandbox_transactions::lost_create_rules::lost_create_parent.
fn parent_facts(sandbox: &Sandbox) -> LostCreateParent<'_> {
    LostCreateParent {
        sandbox: sandbox.id.as_str(),
        managed: sandbox.credential.source.is_managed(),
        next_generation: sandbox.credential.next_generation(),
        current: sandbox.credential.current.is_some(),
        pending: sandbox.credential.pending.is_some(),
    }
}

// formal: core — Borrow the recorded request of the intent; a request of an old worker stays unrecorded. | Credential issuance record | A plain one-to-one projection of both enums. | cma_core_store::sandbox_transactions::lost_create_rules::lost_create_intent
fn intent_facts(intent: &CredentialIssuance) -> LostIntent<'_> {
    let request = match &intent.identity {
        IssuanceIdentity::Prepared {
            provider_identity,
            request_digest,
        } => Some((provider_identity.as_str(), request_digest.as_str())),
        IssuanceIdentity::LegacyUnobserved => None,
    };
    LostIntent {
        sandbox: intent.sandbox_id.as_str(),
        owner: intent.owner.as_str(),
        request_key: &intent.operation_id,
        generation: intent.generation,
        fence: intent.original_fence,
        holder: &intent.original_holder,
        unknown: intent.state == IssuanceState::Unknown,
        request,
    }
}

// formal: core — Name each refused guard read by its own case. | Outbox writer error | One to one, without a default. | cma_core_store::sandbox_transactions::lost_create_rules::guard_read
fn guard_read_error(error: WriterError) -> GuardReadError<mongodb::error::Error> {
    match error {
        WriterError::Invalid(_) => GuardReadError::Invalid,
        WriterError::StaleFence => GuardReadError::StaleFence,
        WriterError::Superseded => GuardReadError::Superseded,
        WriterError::Missing => GuardReadError::Missing,
        WriterError::DuplicateConflict => GuardReadError::DuplicateConflict,
        WriterError::Mongo(error) => GuardReadError::Driver(error),
    }
}

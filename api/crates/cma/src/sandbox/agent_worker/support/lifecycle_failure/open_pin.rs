use super::*;
use crate::store::agent_ownership::FenceError;
use crate::store::agent_worker_transaction::startup_transaction::{self, Outcome, WriteError};
use crate::store::startup_open::{
    record_skills, resolved_skills, RECORD_SKILLS, RESOLVED_SKILLS, SKILL_FAILURE,
};
use cma_am_mongo_primitives::guarded::{check_fence, transition_with_fence_where, FenceCheck};
use cma_operation_runner::fenced_timeout::start_agent_rules::{
    startup_owner_write_confirmation, startup_store_context_matches, startup_store_owner_matches,
    startup_write, startup_write_settlement, StartupOwnerWrite, StartupWrite,
    StartupWriteSettlement,
};
use cma_operation_runner::ownership::OwnerIdentity;
use layer2_core::agent_ownership::execution_authority;
use mongodb::bson::serialize_to_bson;

pub(super) fn fields() -> Document {
    doc! {"startup_open_payload": 1, "startup_open_provenance": 1, (RESOLVED_SKILLS): 1,
    (RECORD_SKILLS): 1, (SKILL_FAILURE): 1, (super::WORKTREE_REFUSAL): 1}
}

type OpenPin = (Confirmed<()>, Option<Document>);

impl ScopedTimeout<'_> {
    pub(super) async fn pin_open(
        &self,
        context: &OperationContext,
        payload: &OpenAgentCompletePayload,
        provenance: &MutationProvenance,
        supplied: Option<&[ResolvedAgentSkill]>,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let deadline = startup_transaction::cutoff(Some(context.lease.deadline_at_ms));
        let attempt = startup_transaction::run_boxed(
            (&self.writes.client, Some(self.writes.ownership.as_ref())),
            &self.claim.lease.owner_member,
            "startup_open_pin",
            deadline,
            &(self, context, payload, provenance, supplied),
            |&(persistence, context, ..)| {
                (!persistence.startup_context_is_current(context))
                    .then_some((Confirmed::Superseded, None))
            },
            |&(persistence, context, payload, provenance, supplied), transaction| {
                Box::pin(persistence.stage_open(
                    context,
                    payload,
                    provenance,
                    supplied,
                    transaction.release(),
                ))
            },
        )
        .await?;
        match startup_write_settlement(attempt) {
            StartupWriteSettlement::Settled(confirmed) => Ok(confirmed),
            StartupWriteSettlement::Deadline => Err(startup_transaction::deadline_error()),
            StartupWriteSettlement::DriverError(error) => {
                Err(startup_transaction::driver_error(error))
            }
            StartupWriteSettlement::Readback(witness) => {
                self.reconcile_update(context, witness).await
            }
        }
    }

    // formal: no decision — Pass the current local scope and both startup identities to cma_operation_runner::fenced_timeout::start_agent_rules::startup_store_context_matches. | sandbox::agent_worker_tests::lifecycle_mongo::startup_rollback_preserves_a_higher_fence_before_resume_and_after_proof
    pub(super) fn startup_context_is_current(&self, ctx: &OperationContext) -> bool {
        let claim = self.claim;
        startup_store_context_matches(
            (self.scope_is_current)(),
            ctx.resource_id(),
            &ctx.lease.observe(),
            ctx.owner_epoch,
            claim.agent.id.as_str(),
            &claim.lease.observe(),
            claim.receiver_epoch,
        )
    }

    // formal: blocked — After local admission, check the stored fence and qualify the actual receiver and guarded ownership write. | MongoDB transaction and receiver authority | Runner checks startup_store_owner_matches and startup_owner_write_confirmation in their original read order. | sandbox::agent_worker_tests::lifecycle_mongo::startup_rollback_preserves_a_higher_fence_before_resume_and_after_proof
    pub(super) async fn check_typed(
        &self,
        ctx: &OperationContext,
        session: &mut ClientSession,
    ) -> Result<Confirmed<()>, WriteError> {
        let claim = self.claim;
        match check_fence(
            &self.writes.agents,
            session,
            ctx.resource_id(),
            ctx.lease.op_fence,
        )
        .await?
        {
            FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
            FenceCheck::Superseded => return Ok(Confirmed::Superseded),
            FenceCheck::Current => {}
        }
        let Some(authority) = execution_authority().filter(|authority| {
            startup_store_owner_matches(
                authority.is_current(),
                OwnerIdentity {
                    agent_id: authority.token.agent_id.as_str(),
                    instance_id: &authority.token.instance_id,
                    epoch: authority.token.epoch,
                    protocol: authority.token.protocol,
                },
                claim.agent.id.as_str(),
                &claim.lease.observe(),
                claim.receiver_epoch,
            )
        }) else {
            return Ok(Confirmed::Superseded);
        };
        let observed = match self
            .writes
            .ownership
            .fence_transaction_typed(&authority.token, session)
            .await
        {
            Ok(()) => StartupOwnerWrite::Written {
                authority_current: authority.is_current(),
            },
            Err(FenceError::Domain(SandboxStoreError::Conflict)) => StartupOwnerWrite::Conflict,
            Err(FenceError::Domain(error)) => StartupOwnerWrite::Failed(WriteError::Store(error)),
            Err(FenceError::Driver(error)) => StartupOwnerWrite::Failed(WriteError::Driver(error)),
        };
        startup_owner_write_confirmation(observed)
    }

    async fn stage_open(
        &self,
        context: &OperationContext,
        payload: &OpenAgentCompletePayload,
        provenance: &MutationProvenance,
        supplied: Option<&[ResolvedAgentSkill]>,
        session: &mut ClientSession,
    ) -> Result<(OpenPin, bool), WriteError> {
        let checked = self.check_typed(context, session).await?;
        if checked != Confirmed::Applied(()) {
            return Ok(((checked, None), false));
        }
        let encode_error =
            |error: mongodb::bson::error::Error| SandboxStoreError::Corrupt(error.to_string());
        let encoded_payload = serialize_to_bson(payload).map_err(encode_error)?;
        let provenance = serialize_to_bson(provenance).map_err(encode_error)?;
        let mut predicate = self.filter(StartupTiming::Executing)?;
        let Some(row) = self
            .writes
            .agents
            .find_one(predicate.clone())
            .projection(fields())
            .session(&mut *session)
            .await?
        else {
            return Ok(((Confirmed::Superseded, None), false));
        };
        match (
            row.get("startup_open_payload"),
            row.get("startup_open_provenance"),
        ) {
            (None, None) if !row.contains_key(RESOLVED_SKILLS) => {
                predicate.insert("startup_open_payload", doc! {"$exists": false});
                predicate.insert("startup_open_provenance", doc! {"$exists": false});
            }
            (Some(existing_payload), Some(existing_provenance))
                if existing_payload == &encoded_payload && existing_provenance == &provenance =>
            {
                predicate.insert("startup_open_payload", existing_payload);
                predicate.insert("startup_open_provenance", existing_provenance);
            }
            (Some(_), Some(existing_provenance)) if existing_provenance == &provenance => {
                return Err(SandboxStoreError::Conflict.into());
            }
            _ => {
                return Err(SandboxStoreError::Corrupt(
                    "Agent startup Open pin has missing or conflicting provenance".into(),
                )
                .into());
            }
        }
        let skills = resolved_skills(&row, &self.claim.agent, payload, supplied)
            .and_then(|skills| serialize_to_bson(&skills).map_err(encode_error))?;
        let current = record_skills(&row);
        if current.is_some_and(|current| current != &skills) {
            return Err(SandboxStoreError::Conflict.into());
        }
        let pin = doc! {"startup_open_payload": encoded_payload,
        "startup_open_provenance": provenance, (RESOLVED_SKILLS): &skills, (RECORD_SKILLS): &skills};
        let mut witness = pin.clone();
        witness.insert("op_lease.phase", "executing");
        if !(self.scope_is_current)() {
            return Ok(((Confirmed::Superseded, None), false));
        }
        if current == Some(&skills) && row.get(RESOLVED_SKILLS) == Some(&skills) {
            return Ok(((Confirmed::Applied(()), Some(witness)), true));
        }
        predicate.insert(RECORD_SKILLS, current.cloned().unwrap_or(Bson::Null));
        let transition = transition_with_fence_where(
            &self.writes.agents,
            session,
            context.resource_id(),
            context.lease.op_fence,
            "starting",
            predicate,
            doc! {"$set": pin},
        )
        .await?;
        match startup_write(confirmed_transition(transition), (), witness) {
            StartupWrite::Commit { value, witness } => {
                Ok(((Confirmed::Applied(value), Some(witness)), true))
            }
            StartupWrite::Abort(confirmed) => Ok(((confirmed, None), false)),
        }
    }
}

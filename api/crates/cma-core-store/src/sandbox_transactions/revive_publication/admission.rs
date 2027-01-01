//! Admit a Revive on the image that the Sandbox already ran.

use crate::retained_provider_readback::ReviveCredentialRenewal;
use crate::sandbox_transactions::{conflict, corrupt, ApplyError};
use crate::segment_response::ReadObservation;
use crate::CoreStore;
use cma_kit_mongo::signed;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, Sandbox};
use mongodb::bson::{self, Bson, Document};
use mongodb::ClientSession;
use serde::Serialize;

use super::rules::{
    credential_renewal, parked_before_revive, pinned_image, planned_revive_matches,
    revive_predecessor, CredentialRenewal, Predecessor,
};
use super::{Step, PAUSE_PROOF, PREDECESSOR};

/// One retained operation, ready to replace the row that was read.
pub struct RetainedOperation<'a> {
    pub previous: &'a Sandbox,
    pub row: &'a Document,
    pub next: &'a Sandbox,
    pub lease: &'a ActiveOpLease,
    pub fields: Document,
}

/// A Revive that was planned from the row that was read.
#[derive(Clone, Copy)]
pub struct ReviveCandidate<'a> {
    pub current: &'a Sandbox,
    pub row: &'a Document,
    pub next: &'a Sandbox,
    pub lease: &'a ActiveOpLease,
    pub owner_epoch: u64,
}

/// The steps of the other owners. `P` is the proof that an owner stopped the
/// Agents before the Pause.
pub struct ReviveAdmissionCalls<S, P> {
    pub read_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
    /// Read the paused row and refuse it when no Revive may start from it.
    pub read_row: for<'a> fn(&'a S, &'a mut ClientSession, &'a Sandbox) -> Step<'a, Document>,
    pub operation_fields: fn(&Document, &Sandbox, u64) -> Result<Document, ApplyError>,
    pub pause_proof:
        fn(&Document, &Sandbox, Option<&ActiveOpLease>) -> Result<Option<P>, ApplyError>,
    pub immutable_image: fn(&str) -> bool,
    pub stage: for<'a> fn(&'a S, &'a mut ClientSession, RetainedOperation<'a>) -> Step<'a, ()>,
}

/// The operation that parked the Agents of a paused Sandbox.
///
/// It is captured before the Revive replaces the lease of the parent. After a
/// rolled back Revive the original parking operation is read again, so that
/// the paused children and their closure proofs still match.
#[doc(hidden)]
// formal: blocked — Take the lease of the parent, or decode the parking operation that its row keeps. | BSON | Decided by sandbox_transactions::revive_publication::rules::revive_predecessor and sandbox_transactions::revive_publication::rules::parked_before_revive. | revive_publication::a_retried_revive_keeps_its_parking_operation
pub fn parking_operation(
    row: &Document,
    source: &Sandbox,
) -> Result<Option<ActiveOpLease>, ApplyError> {
    let lease = source.operation_lease();
    let named = lease.map(|lease| (lease.op_kind, lease.phase));
    match (revive_predecessor(source.status, named), lease) {
        (Predecessor::Current, Some(lease)) => Ok(Some(lease.clone())),
        (Predecessor::Stored, Some(revive)) => {
            let stored = row.get(PREDECESSOR).ok_or_else(conflict)?;
            if stored == &Bson::Null {
                return Ok(None);
            }
            let prior: ActiveOpLease =
                bson::deserialize_from_bson(stored.clone()).map_err(corrupt)?;
            if !parked_before_revive(prior.op_kind, prior.op_fence, revive.originating_fence()) {
                return Err(conflict());
            }
            Ok(Some(prior))
        }
        _ => Ok(None),
    }
}

/// The credential generation that this Revive must issue.
#[doc(hidden)]
// formal: core — Read the end of the current credential and plan the next generation only when it is needed. | sandbox_transactions::revive_publication::rules::credential_renewal
pub fn renewal_of(
    sandbox: &Sandbox,
    deadline_at_ms: i64,
) -> Result<Option<ReviveCredentialRenewal>, ApplyError> {
    let credential = &sandbox.credential;
    let current = credential.current.as_ref().map(|current| {
        (
            layer2_core::seconds_from_rfc3339(&current.expires_at),
            current.generation,
        )
    });
    match credential_renewal(
        credential.source.is_managed(),
        current,
        deadline_at_ms,
        credential.service_access_generation_floor(),
    ) {
        CredentialRenewal::Keep => Ok(None),
        CredentialRenewal::Refuse => Err(conflict()),
        CredentialRenewal::Renew => ReviveCredentialRenewal::for_next_generation(sandbox)
            .map(Some)
            .map_err(ApplyError::Domain),
    }
}

/// The complete fields of an admitted Revive, shared with the loss of a runtime.
// formal: blocked — Encode the operation, its predecessor, its image and its credential. | BSON and Layer 2 Sandbox aggregate | Decided by sandbox_transactions::revive_publication::rules::pinned_image. | revive_publication::an_admitted_revive_stores_its_whole_plan
pub fn revive_fields<S, P: Serialize>(
    revive: ReviveCandidate<'_>,
    calls: &ReviveAdmissionCalls<S, P>,
) -> Result<Document, ApplyError> {
    let ReviveCandidate {
        current: source,
        row,
        next,
        lease,
        owner_epoch,
    } = revive;
    let image = source
        .retained_runtime_binding()
        .map(|binding| binding.runtime_version.as_str());
    let image = pinned_image(image, calls.immutable_image).ok_or_else(conflict)?;
    let mut fields = (calls.operation_fields)(row, next, owner_epoch)?;
    let predecessor = parking_operation(row, source)?;
    let pause_proof = (calls.pause_proof)(row, source, predecessor.as_ref())?;
    fields.insert(
        PREDECESSOR,
        bson::serialize_to_bson(&predecessor).map_err(corrupt)?,
    );
    fields.insert(
        PAUSE_PROOF,
        bson::serialize_to_bson(&pause_proof).map_err(corrupt)?,
    );
    let generation = next.lifecycle.runtime_generation_high_water;
    fields.insert(
        "runtime_generation",
        signed(generation, "runtime generation").map_err(corrupt)?,
    );
    fields.insert("runtime_image", image);
    if let Some(target) = next.pending_followup_update() {
        fields.insert("pending_followup_update", target);
    }
    let renewal = renewal_of(next, lease.deadline_at_ms)?;
    fields.insert(
        "op_revive_credential_renewal",
        bson::serialize_to_bson(&renewal).map_err(corrupt)?,
    );
    Ok(fields)
}

impl CoreStore {
    /// Stage the same-image first leg of a scoped retained runtime grant.
    /// The caller fences the grant and idle cohort and commits the transaction.
    // formal: blocked — Plan the transition again from the stored rows and stage it when it is the requested one. | MongoDB transaction and Layer 2 Sandbox aggregate | Decided by sandbox_transactions::revive_publication::rules::planned_revive_matches. | revive_publication::only_the_requested_plan_is_staged
    pub async fn stage_runtime_transition<S, P: Serialize, O: ReadObservation>(
        &self,
        store: &S,
        session: &mut ClientSession,
        (current, next): (&Sandbox, &Sandbox),
        (lease, owner_epoch): (&ActiveOpLease, u64),
        observe: impl FnOnce(&str) -> O,
        calls: &ReviveAdmissionCalls<S, P>,
    ) -> Result<(), ApplyError> {
        let row = (calls.read_row)(store, session, current).await?;
        let transition = next
            .admitted_retained_runtime_transition()
            .ok_or_else(conflict)?;
        let agents = self
            .load_sandbox_agents(&current.id, session, observe, calls.read_agent)
            .await?;
        let mut planned = current.clone();
        planned
            .begin_retained_runtime_transition(
                transition.request.clone(),
                &agents,
                next.updated_at.clone(),
                lease.clone(),
            )
            .map_err(|_| conflict())?;
        if !planned_revive_matches(&planned, next, |planned, next| planned == next) {
            return Err(conflict());
        }
        let revive = ReviveCandidate {
            current,
            row: &row,
            next,
            lease,
            owner_epoch,
        };
        self.stage_revive(store, session, revive, calls).await
    }

    /// Stage an admitted Revive and fence the Agents that never had a lease.
    // formal: blocked — Write the parent first, then its children. | MongoDB transaction | No choice here. | revive_publication::an_admitted_revive_stores_its_whole_plan
    pub async fn stage_revive<S, P: Serialize>(
        &self,
        store: &S,
        session: &mut ClientSession,
        revive: ReviveCandidate<'_>,
        calls: &ReviveAdmissionCalls<S, P>,
    ) -> Result<(), ApplyError> {
        let operation = RetainedOperation {
            previous: revive.current,
            row: revive.row,
            next: revive.next,
            lease: revive.lease,
            fields: revive_fields(revive, calls)?,
        };
        (calls.stage)(store, session, operation).await?;
        self.fence_leaseless_agents(session, revive.next, revive.lease)
            .await
    }
}

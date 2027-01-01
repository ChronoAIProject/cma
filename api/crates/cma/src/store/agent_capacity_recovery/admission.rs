//! Exact storage boundary. The caller owns the existing transaction and MUST
//! abort it on every error; no recovery effect is permitted until commit proof.
use cma_core_store::agent_capacity_recovery::admission_source::{
    recovery_admission_source_ready, recovery_checkpoint_digest_matches,
};
use cma_core_store::credit_standing::CreditPreflight;
use layer2_core::resource_access::AuthorizedResource;
use layer2_core::sandbox::{
    agent_capacity_recovery::state::{RecoveryRequest, RecoveryWork},
    store::SandboxStoreError,
    Agent,
};
use mongodb::bson::{spec::BinarySubtype, Binary};

use super::{authority, records, source};
use crate::store::{
    agent_log_integrity::{AppendCapacity, TransactionLogError},
    agent_log_segments::{
        capture,
        publication::{Publication, PublicationIdentity},
        transaction_scope::{CreditScope, TransactionScope},
        writer_admission::{Admission, AdmissionKind},
        writer_bootstrap::BootstrapPlan,
        writer_commit::{self, AggregateUpdate, PublicationInput},
    },
    agents::agent_replacement_fields,
    sandbox_mongo::MongoSandboxStore,
};

pub(in crate::store) struct AdmissionRequest<'a> {
    pub authorized: &'a AuthorizedResource,
    pub request: &'a RecoveryRequest,
    pub admission: &'a Admission,
    pub bootstrap: Option<&'a BootstrapPlan>,
    pub checkpoint_digest: Option<[u8; 32]>,
    pub now: &'a str,
    pub credit: Option<&'a CreditPreflight>,
}

pub(in crate::store) struct AdmittedRecovery {
    pub work: RecoveryWork,
    pub agent: Agent,
    pub publication: Publication,
}

/// The separate process gate is checked by the admission service. This helper
/// still requires S4's exact CapacityRecovery admission with BOTH durable gates;
/// an ordinary publication admission cannot grant recovery.
pub(in crate::store) async fn persist_admission(
    store: &MongoSandboxStore,
    input: AdmissionRequest<'_>,
    scope: &mut TransactionScope<'_>,
) -> Result<AdmittedRecovery, TransactionLogError> {
    let current =
        authority::capture(store, input.authorized, &input.request.agent_id, scope).await?;
    let context = current.context()?;
    let captured = capture::capture_transaction(store.logs(), context.agent, scope).await?;
    if !recovery_admission_source_ready(
        source::source_format(captured.format()),
        input.bootstrap.is_some(),
    ) {
        return Err(SandboxStoreError::Unavailable(
            "capacity recovery requires a certified staged legacy generation".into(),
        )
        .into());
    }
    let (plan, checkpoint_digest) =
        source::recovery_plan(store, &context, &captured, input.request, scope).await?;
    if !recovery_checkpoint_digest_matches(
        checkpoint_digest.as_ref(),
        input.checkpoint_digest.as_ref(),
    ) {
        return Err(SandboxStoreError::Conflict.into());
    }
    let work = RecoveryWork::prepare(input.request.clone(), &plan, &context)
        .map_err(|_| SandboxStoreError::Conflict)?;
    let next = plan
        .fenced_agent(&context, input.now)
        .map_err(|_| SandboxStoreError::Conflict)?;
    let identity = work
        .admission_identity()
        .map_err(|_| SandboxStoreError::Conflict)?;
    let operation = PublicationIdentity {
        key: identity.key,
        fingerprint: Binary {
            subtype: BinarySubtype::Generic,
            bytes: identity.fingerprint.to_vec(),
        },
        appended_at: identity.appended_at,
    };
    // The immutable publication keeps the original request timestamp across
    // delayed/known-aborted attempts; wall-clock admission time is not its identity.
    let stored = records::StoredRecovery::new(&next, work.clone(), &[], &operation.appended_at)?;
    input
        .admission
        .permits(context.agent, &operation, AdmissionKind::CapacityRecovery)?;
    scope
        .check_parent_credit(store, context.sandbox, input.credit)
        .await
        .map_err(TransactionLogError::Driver)??;
    let prepared = writer_commit::prepare(
        store.logs(),
        scope,
        &captured,
        PublicationInput {
            operation: &operation,
            current: context.agent,
            next: &next,
            logs: &[],
            capacity: AppendCapacity::Normal,
            result_digest: stored.result.digest(&work)?,
        },
        input.bootstrap,
        Some(input.admission),
    )
    .await
    .inspect_err(|_error| {
        #[cfg(test)]
        eprintln!("capacity admission writer prepare refused: {_error:?}");
    })?;
    let filter = source::fence_filter_scoped(store, context.agent, scope).await?;
    // No user input or synthetic event is materialized. A carrier/parent/CAS
    // failure aborts the same transaction as the seal, successor and Publication.
    records::insert(store, &stored, scope).await?;
    authority::fence_parents(store, &current, scope)
        .await
        .inspect_err(|_error| {
            #[cfg(test)]
            eprintln!("capacity admission parent fence refused: {_error:?}");
        })?;
    authority::require(input.authorized)?;
    let publication = writer_commit::persist(
        store.logs(),
        scope,
        prepared,
        AggregateUpdate {
            filter,
            fields: agent_replacement_fields(&next)?,
        },
    )
    .await
    .inspect_err(|_error| {
        #[cfg(test)]
        eprintln!("capacity admission writer persist refused: {_error:?}");
    })?;
    Ok(AdmittedRecovery {
        work,
        agent: next,
        publication,
    })
}

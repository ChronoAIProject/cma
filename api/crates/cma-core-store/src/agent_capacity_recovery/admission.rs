//! Exact storage boundary. The caller owns the existing transaction and MUST
//! abort it on every error; no recovery effect is permitted until commit proof.
use super::{
    admission_source::{recovery_admission_source_ready, recovery_checkpoint_digest_matches},
    authority::{self, RecoveryStore},
    records::{self, StoredRecovery},
    source,
};
use crate::{
    agent_log_segments::{
        capture,
        publication::{Publication, PublicationIdentity},
        read_observation::ReadPort,
        transaction_scope::TransactionScope,
        writer_admission::{Admission, AdmissionKind},
        writer_bootstrap::BootstrapPlan,
        writer_commit::{self, rules::publication_source, AggregateUpdate, PublicationInput},
        writer_plan::AppendCapacity,
        TransactionLogError,
    },
    credit_standing::ParentCredit,
    sandbox_storage::agent_records::agent_replacement_fields,
};
use layer2_core::{
    resource_access::AuthorizedResource,
    sandbox::{
        agent_capacity_recovery::state::{RecoveryRequest, RecoveryWork},
        store::SandboxStoreError,
        Agent,
    },
};
use mongodb::bson::{spec::BinarySubtype, Binary};

pub struct AdmissionRequest<'a, A> {
    pub authorized: &'a AuthorizedResource,
    pub request: &'a RecoveryRequest,
    pub admission: &'a Admission,
    pub bootstrap: Option<&'a BootstrapPlan>,
    pub checkpoint_digest: Option<[u8; 32]>,
    pub now: &'a str,
    pub credit: ParentCredit<'a, A>,
}

pub struct AdmittedRecovery {
    pub work: RecoveryWork,
    pub agent: Agent,
    pub publication: Publication,
}

// The immutable publication keeps the original request timestamp across
// delayed/known-aborted attempts; wall-clock admission time is not its identity.
#[doc(hidden)]
// formal: blocked — Name the publication of this work by its original request. | Layer 2 recovery work and BSON binary | The domain derives the key, the digest and the time, and every refusal of it is a conflict. | recovery_admission::a_publication_is_named_by_the_original_request
pub fn admission_operation(work: &RecoveryWork) -> Result<PublicationIdentity, SandboxStoreError> {
    let identity = work
        .admission_identity()
        .map_err(|_| SandboxStoreError::Conflict)?;
    Ok(PublicationIdentity {
        key: identity.key,
        fingerprint: Binary {
            subtype: BinarySubtype::Generic,
            bytes: identity.fingerprint.to_vec(),
        },
        appended_at: identity.appended_at,
    })
}

/// The separate process gate is checked by the admission service. This helper
/// still requires S4's exact CapacityRecovery admission with BOTH durable gates;
/// an ordinary publication admission cannot grant recovery.
// formal: core — Admit only a segmented log or a staged legacy one, whose checkpoint is the prepared one. | MongoDB driver, BSON and Layer 2 plan | Capture the access and the log, check the admission, write the carrier and fence the parents. Ask the authority last before the single publication. Also decided by agent_capacity_recovery::admission_source::recovery_checkpoint_digest_matches, agent_log_segments::writer_commit::rules::publication_source. | agent_capacity_recovery::admission_source::recovery_admission_source_ready
pub async fn persist_admission<A: Sync, P: ReadPort>(
    store: &RecoveryStore<'_, A, P>,
    input: AdmissionRequest<'_, A>,
    scope: &mut TransactionScope<'_>,
) -> Result<AdmittedRecovery, TransactionLogError> {
    let current = authority::capture(
        &store.lineage,
        input.authorized,
        &input.request.agent_id,
        scope,
    )
    .await?;
    let context = current.context()?;
    let captured = capture::capture_transaction(store.log, context.agent, scope).await?;
    if !recovery_admission_source_ready(
        publication_source(captured.format()),
        input.bootstrap.is_some(),
    ) {
        return Err(SandboxStoreError::Unavailable(
            "capacity recovery requires a certified staged legacy generation".into(),
        )
        .into());
    }
    let (plan, checkpoint_digest) =
        source::recovery_plan(store.log, &context, &captured, input.request, scope).await?;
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
    let operation = admission_operation(&work)?;
    let stored = StoredRecovery::new(&next, work.clone(), &[], &operation.appended_at)?;
    input
        .admission
        .permits(context.agent, &operation, AdmissionKind::CapacityRecovery)?;
    let ParentCredit { preflight, check } = input.credit;
    let (application, session) = (store.log.application, scope.session());
    check(application, session, context.sandbox, preflight)
        .await
        .map_err(TransactionLogError::Driver)??;
    let prepared = writer_commit::prepare(
        store.log,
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
    .await?;
    let filter = source::fence_filter_scoped(store.log, context.agent, scope).await?;
    // No user input or synthetic event is materialized. A carrier/parent/CAS
    // failure aborts the same transaction as the seal, successor and Publication.
    records::insert(store.core, &stored, scope).await?;
    authority::fence_parents(&store.lineage, &current, scope).await?;
    authority::require(input.authorized)?;
    let aggregate = AggregateUpdate {
        filter,
        fields: agent_replacement_fields(&next)?,
    };
    let publication = writer_commit::persist(store.log, scope, prepared, aggregate).await?;
    Ok(AdmittedRecovery {
        work,
        agent: next,
        publication,
    })
}

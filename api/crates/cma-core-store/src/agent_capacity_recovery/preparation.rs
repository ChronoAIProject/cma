//! Admission preparation occurs before the sole publication transaction. A
//! preexisting admission with no proven publication is never treated as fresh.
use super::{
    admission::admission_operation,
    authority::{self, RecoveryStore},
    commit_result::RecoveryCommit,
    source, transactions,
};
use crate::{
    agent_log_segments::{
        capture,
        current_publication::rules::witness_source,
        log_store::agent_database,
        transaction_scope::{TransactionIdentity, TransactionScope},
        writer_admission::{self, Admission, AdmissionKind},
        writer_bootstrap::{self, BootstrapPlan},
        writer_commit::PublicationStore,
        writer_gate::slots,
        TransactionLogError,
    },
    transaction_terminal::{guarded::GuardedTerminal as _, publication::start_transaction},
};
use layer2_core::{
    resource_access::AuthorizedResource,
    sandbox::{
        agent_capacity_recovery::{
            ports::{CommitOutcome, RecoveryError},
            state::{RecoveryRequest, RecoveryWork},
        },
        store::SandboxStoreError,
    },
};
use mongodb::bson::DateTime;

#[doc(hidden)]
pub mod rules;
use rules::{fresh_admission, staging_permit};

pub struct Prepared {
    pub admission: Admission,
    pub bootstrap: Option<BootstrapPlan>,
    pub checkpoint_digest: Option<[u8; 32]>,
}

// formal: core — Prepare only an operation that no earlier attempt has admitted. | MongoDB driver, BSON and Layer 2 plan | Read the source in one transaction that is always aborted. Admit the gates and claim the slot in a second one, and stage a legacy log only after its commit. Also decided by agent_capacity_recovery::preparation::rules::staging_permit, agent_log_segments::current_publication::rules::witness_source. | agent_capacity_recovery::preparation::rules::fresh_admission
pub async fn prepare<S: PublicationStore<Identity = TransactionIdentity>>(
    store: &RecoveryStore<'_, S>,
    authorized: &AuthorizedResource,
    request: &RecoveryRequest,
) -> Result<CommitOutcome<Prepared>, RecoveryError> {
    let mut session = store
        .log
        .client()
        .start_session()
        .await
        .map_err(|_| RecoveryError::Unavailable)?;
    let mut scope = TransactionScope::start(&mut session)
        .await
        .map_err(|_| RecoveryError::Unavailable)?;
    let source = async {
        let current =
            authority::capture(&store.lineage, authorized, &request.agent_id, &mut scope).await?;
        let context = current.context()?;
        let captured = capture::capture_transaction(store.log, context.agent, &mut scope).await?;
        let (plan, checkpoint_digest) =
            source::recovery_plan(store.log, &context, &captured, request, &mut scope).await?;
        let work = RecoveryWork::prepare(request.clone(), &plan, &context)
            .map_err(|_| SandboxStoreError::Conflict)?;
        Ok::<_, TransactionLogError>((
            context.agent.clone(),
            admission_operation(&work)?,
            !witness_source(captured.format()),
            checkpoint_digest,
        ))
    }
    .await;
    let _ = scope.release().abort_guarded().await;
    let (agent, operation, legacy, checkpoint_digest) = source.map_err(transactions::error)?;

    // This separate transaction admits both durable gates and claims the exact
    // preparation slot. It contains no source proof and no native operation.
    start_transaction(&mut session)
        .await
        .map_err(|_| RecoveryError::Unavailable)?;
    let database = agent_database(store.log);
    let prepared = async {
        if writer_admission::read(&database, &agent, &operation, &mut session)
            .await?
            .is_some()
        {
            return Ok(None);
        }
        let admission = writer_admission::admit_publication(
            &database,
            &agent,
            &operation,
            AdmissionKind::CapacityRecovery,
            &layer2_core::now_rfc3339(),
            &mut session,
        )
        .await?;
        let permit = if legacy {
            let now = DateTime::now();
            slots::claim(&database, &agent, &operation, &admission, now, &mut session).await?
        } else {
            None
        };
        Ok::<_, TransactionLogError>(Some((admission, permit)))
    }
    .await;
    // Missing carrier after a prior admitted attempt is unresolved. An absent
    // publication cannot prove that its transaction never committed.
    let commit = transactions::resolve(&mut session, prepared).await?;
    let (admission, permit) = match fresh_admission(commit) {
        RecoveryCommit::Recorded(prepared) => prepared,
        RecoveryCommit::Unknown => return Ok(CommitOutcome::Unknown),
        RecoveryCommit::KnownAbort => return Ok(CommitOutcome::KnownAbort),
    };
    let bootstrap =
        match staging_permit(legacy, permit).map_err(|_| RecoveryError::InvalidEvidence)? {
            Some(permit) => Some(
                writer_bootstrap::stage(store.log, &agent, &operation, &admission, permit)
                    .await
                    .map_err(transactions::error)?,
            ),
            None => None,
        };
    Ok(CommitOutcome::Recorded(Prepared {
        admission,
        bootstrap,
        checkpoint_digest,
    }))
}

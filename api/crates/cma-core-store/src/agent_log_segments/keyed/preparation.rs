//! Admit and stage one keyed append before its publication transaction.
use super::{
    domain, driver,
    rules::{checks_index, prepared_source, PreparedSource},
};
use crate::agent_log_segments::log_store::AgentLogs;
use crate::agent_log_segments::read_observation::ReadPort;
use crate::{
    agent_log_segments::{
        log_store::agent_database,
        publication::PublicationIdentity,
        source_keys,
        writer_admission::{self, Admission, AdmissionKind},
        writer_bootstrap::{self, BootstrapPlan},
        writer_gate::slots,
        writer_transactions::rules::{commit_result, CommitResult},
        TransactionLogError,
    },
    transaction_terminal::{
        guarded::GuardedTerminal as _,
        publication::{commit_transaction, start_transaction},
    },
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::bson::DateTime;

// formal: core — Stage a source only under the permit of its own admission. | MongoDB driver | Check the index, then admit and claim in one guarded transaction before staging starts. | agent_log_segments::keyed::rules::prepared_source
pub async fn prepare<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    current: &Agent,
    operation: &PublicationIdentity,
    kind: Option<AdmissionKind>,
) -> Result<(Option<Admission>, Option<BootstrapPlan>), SandboxStoreError> {
    let Some(kind) = kind else {
        return Ok((None, None));
    };
    let database = agent_database(store);
    if checks_index(kind) {
        source_keys::require_index::<P>(&database, None)
            .await
            .map_err(domain)?;
    }
    let mut session = store.client.start_session().await.map_err(driver)?;
    start_transaction(&mut session).await.map_err(driver)?;
    let result = async {
        let admission = writer_admission::admit_publication(
            &database,
            current,
            operation,
            kind,
            &layer2_core::now_rfc3339(),
            &mut session,
        )
        .await?;
        let permit = slots::claim(
            &database,
            current,
            operation,
            &admission,
            DateTime::now(),
            &mut session,
        )
        .await?;
        Ok::<_, TransactionLogError>((admission, permit))
    }
    .await;
    let (admission, permit) = match result {
        Ok(value) => value,
        Err(error) => {
            let _ = session.abort_guarded().await;
            return Err(domain(error));
        }
    };
    match commit_result(commit_transaction(&mut session).await) {
        CommitResult::Stored => {}
        CommitResult::Unknown => {
            return Err(SandboxStoreError::Unavailable(
                "Agent log admission outcome is unknown; retain the original identity before retry"
                    .into(),
            ))
        }
        CommitResult::Conflict => {
            let _ = session.abort_guarded().await;
            return Err(SandboxStoreError::Conflict);
        }
        CommitResult::Failed(error) => return Err(driver(error)),
    }
    let bootstrap = match prepared_source(kind, permit) {
        PreparedSource::Stage(permit) => Some(
            writer_bootstrap::stage(store, current, operation, &admission, permit)
                .await
                .map_err(domain)?,
        ),
        PreparedSource::Segmented => None,
        PreparedSource::Refused => return Err(SandboxStoreError::Conflict),
    };
    Ok((Some(admission), bootstrap))
}

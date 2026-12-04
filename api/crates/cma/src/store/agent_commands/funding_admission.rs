use std::time::SystemTime;

use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, BeginFundingAdmission, CommandLedgerError, CommandReservation,
    FundingAdmissionAttempt, FundingRefusalReason,
};
use mongodb::bson::doc;
use mongodb::ClientSession;

use super::super::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
use super::{records, ApplyError, MongoSandboxStore};
use crate::store::transaction_terminal::GuardedTerminal as _;

pub(super) const AGENT_MARKER: &str = "has_funding_admission_attempts";

async fn receipt(
    store: &MongoSandboxStore,
    request: &CommandReservation,
    session: &mut ClientSession,
) -> Result<Option<AdmittedAgentCommand>, ApplyError> {
    Ok(store
        .agent_commands
        .find_one(doc! { "scope": request.scope(), "key_sha256": &request.key_sha256 })
        .session(session)
        .await?
        .as_ref()
        .map(records::read)
        .transpose()?)
}

async fn current(
    store: &MongoSandboxStore,
    id: &str,
    session: &mut ClientSession,
) -> Result<Option<FundingAdmissionAttempt>, ApplyError> {
    store
        .agent_command_funding_attempts
        .find_one(doc! { "_id": id })
        .session(session)
        .await?
        .map(|row| {
            let data = row
                .get_document("attempt")
                .map_err(|_| CommandLedgerError::Corrupt)?;
            mongodb::bson::deserialize_from_document(data.clone())
                .map_err(|_| CommandLedgerError::Corrupt.into())
        })
        .transpose()
}

async fn write(
    store: &MongoSandboxStore,
    id: &str,
    request: &CommandReservation,
    attempt: &FundingAdmissionAttempt,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let data =
        mongodb::bson::serialize_to_document(attempt).map_err(|_| CommandLedgerError::Corrupt)?;
    store
        .agent_command_funding_attempts
        .update_one(
            doc! { "_id": id },
            doc! { "$set": {"document_schema_version": 1_i64, "attempt": data, "agent_id": request.envelope.agent_id.as_str()} },
        )
        .upsert(true)
        .session(session)
        .await?;
    Ok(())
}

async fn open(store: &MongoSandboxStore) -> Result<ClientSession, CommandLedgerError> {
    let mut session = store
        .client
        .start_session()
        .await
        .map_err(|_| CommandLedgerError::Unavailable)?;
    start_transaction(&mut session)
        .await
        .map_err(|_| CommandLedgerError::Unavailable)?;
    Ok(session)
}

async fn finish<T>(
    session: &mut ClientSession,
    result: Result<T, ApplyError>,
) -> Result<T, CommandLedgerError> {
    match result {
        Ok(value) => match commit_transaction(session).await {
            CommitOutcome::Committed => Ok(value),
            _ => Err(CommandLedgerError::Unavailable),
        },
        Err(error) => {
            let _ = session.abort_guarded().await;
            Err(match error {
                ApplyError::Domain(error) => error,
                ApplyError::Driver(_) => CommandLedgerError::Unavailable,
            })
        }
    }
}

pub(super) async fn begin(
    store: &MongoSandboxStore,
    request: &CommandReservation,
) -> Result<BeginFundingAdmission, CommandLedgerError> {
    request.validate()?;
    let mut session = open(store).await?;
    let result = async {
        if let Some(existing) = receipt(store, request, &mut session).await? {
            return Ok(BeginFundingAdmission::Existing(Box::new(existing)));
        }
        let key = FundingAdmissionAttempt::key(request);
        let current = current(store, &key, &mut session).await?;
        let decision =
            FundingAdmissionAttempt::start(current.as_ref(), request, SystemTime::now())?;
        if let BeginFundingAdmission::Started(attempt) = &decision {
            // Serialize new control records against closing the parent for
            // retirement. Archive capture must see every pre-existing intent.
            let parent = store.sandboxes.update_one(
                doc! { "_id": request.parent.sandbox_id.as_str(),
                    "owner": request.parent.owner.as_str(),
                    "status": { "$nin": ["retiring", "retired"] },
                    "record.status": { "$nin": ["retiring", "retired"] },
                    "document_schema_version": super::super::work_schema::versions(),
                },
                doc! { "$inc": { "agent_command_admission_fence": 1_i64 } },
            )
            .session(&mut session)
            .await?;
            if parent.matched_count != 1 {
                return Err(CommandLedgerError::NotAdmissible.into());
            }
            // Compete with the ordinary command writer even when both read an
            // absent attempt row. Neither transaction can commit behind the other.
            let agent = store
                .agents
                .update_one(
                    doc! { "_id": request.envelope.agent_id.as_str(), "sandbox_id": request.parent.sandbox_id.as_str() },
                    doc! { "$inc": { "agent_command_admission_fence": 1_i64 }, "$set": { AGENT_MARKER: true } },
                )
                .session(&mut session)
                .await?;
            if agent.matched_count != 1 {
                return Err(CommandLedgerError::NotFound.into());
            }
            request.require_current_authority()?;
            write(store, &key, request, attempt, &mut session).await?;
        }
        Ok(decision)
    }
    .await;
    finish(&mut session, result).await
}

pub(super) async fn refuse(
    store: &MongoSandboxStore,
    request: &CommandReservation,
    expected: &FundingAdmissionAttempt,
    reason: FundingRefusalReason,
) -> Result<FundingAdmissionAttempt, CommandLedgerError> {
    let refused = expected.refused(reason, SystemTime::now());
    replace_pending(store, request, expected, &refused, false).await?;
    Ok(refused)
}

pub(super) async fn recover(
    store: &MongoSandboxStore,
    request: &CommandReservation,
    expected: &FundingAdmissionAttempt,
) -> Result<(), CommandLedgerError> {
    replace_pending(store, request, expected, &expected.recoverable(), true).await
}

async fn replace_pending(
    store: &MongoSandboxStore,
    request: &CommandReservation,
    expected: &FundingAdmissionAttempt,
    next: &FundingAdmissionAttempt,
    recover: bool,
) -> Result<(), CommandLedgerError> {
    if !recover {
        request.require_current_authority()?;
    }
    let mut session = open(store).await?;
    let result = async {
        if receipt(store, request, &mut session).await?.is_some() {
            return if recover {
                Ok(())
            } else {
                Err(CommandLedgerError::Unavailable.into())
            };
        }
        let key = FundingAdmissionAttempt::key(request);
        let current = current(store, &key, &mut session).await?;
        if recover && !expected.owns_pending(current.as_ref()) {
            return Ok(());
        }
        FundingAdmissionAttempt::require_writer(current.as_ref(), Some(expected), request)?;
        write(store, &key, request, next, &mut session).await
    }
    .await;
    finish(&mut session, result).await
}

pub(super) async fn fence_writer(
    store: &MongoSandboxStore,
    request: &CommandReservation,
    expected: Option<&FundingAdmissionAttempt>,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let key = FundingAdmissionAttempt::key(request);
    let current = current(store, &key, session).await?;
    FundingAdmissionAttempt::require_writer(current.as_ref(), expected, request)?;
    if let Some(attempt) = expected {
        write(store, &key, request, &attempt.admitted(), session).await?;
    }
    Ok(())
}

use super::{commit_transaction, unavailable, CommitOutcome, Intent, MongoError};
use super::{MongoNativePoolAdmission, RegisterError};
use crate::store::sandbox_mongo::{
    abort_with_acknowledgment, is_confirmed_body_retry, transient_retry_delay,
};
use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::sandbox::store::WorkAuthority;
use layer3_adapter::AdapterError;
use mongodb::error::{ErrorKind, WriteFailure};
use mongodb::ClientSession;

const MAX_ATTEMPTS: usize = 3;
const WRITE_CONFLICT: i32 = 112;
const NO_SUCH_TRANSACTION: i32 = 251;

struct AttemptFailure {
    error: AdapterError,
    phase: &'static str,
    outcome: &'static str,
    code: Option<i32>,
    retryable: bool,
}

impl MongoNativePoolAdmission {
    pub(super) async fn reserve_allocation(
        &self,
        intent: Intent,
    ) -> layer3_adapter::Result<String> {
        let permit = intent.permit();
        for attempt in 0..MAX_ATTEMPTS {
            if attempt > 0 {
                tokio::time::sleep(transient_retry_delay(attempt)).await;
            }
            let failure = match self.reserve_allocation_once(&intent, &permit).await {
                Ok(()) => return Ok(permit),
                Err(failure) => failure,
            };
            let retry = failure.retryable && attempt + 1 < MAX_ATTEMPTS;
            tracing::info!(
                attempt = attempt + 1,
                phase = failure.phase,
                outcome = failure.outcome,
                driver_code = failure.code,
                retry,
                "Native pool allocation reservation failed"
            );
            if !retry {
                return Err(failure.error);
            }
        }
        unreachable!("last attempt returns its outcome")
    }

    async fn reserve_allocation_once(
        &self,
        intent: &Intent,
        permit: &str,
    ) -> Result<(), AttemptFailure> {
        WorkAuthority::current().map_err(|_| AttemptFailure {
            error: unavailable(),
            phase: "authority",
            outcome: "refused",
            code: None,
            retryable: false,
        })?;
        let mut session = self
            .open_session()
            .await
            .map_err(|failure| AttemptFailure {
                error: unavailable(),
                phase: failure.phase,
                outcome: "unavailable",
                code: failure.code,
                retryable: false,
            })?;
        if let Err(error) = self.register(intent, permit, &mut session).await {
            return Err(settle_body_failure(&mut session, error).await);
        }
        let (driver, outcome, retryable) = match commit_transaction(&mut session).await {
            CommitOutcome::Committed => return Ok(()),
            CommitOutcome::Retry(error) => {
                let conflict = write_conflict(&error);
                (error, "aborted", conflict)
            }
            CommitOutcome::Unknown(error) => (error, "unknown", false),
            CommitOutcome::Failed(error) => (error, "failed", false),
        };
        Err(AttemptFailure {
            error: unavailable(),
            phase: "commit",
            outcome,
            code: driver_code(&driver),
            retryable,
        })
    }
}

async fn settle_body_failure(session: &mut ClientSession, error: RegisterError) -> AttemptFailure {
    let (phase, driver) = match &error {
        RegisterError::Gate(driver) => ("gate", driver),
        RegisterError::Permit(driver) => ("permit", driver),
    };
    let code = driver_code(driver);
    let conflict = write_conflict(driver);
    let (outcome, abort_ok) = if conflict {
        // MongoDB can discard the transaction on the failing body command.
        // NoSuchTransaction from its explicit abort confirms nothing can commit.
        match abort_with_acknowledgment(session).await {
            Ok(()) => ("aborted", true),
            Err(error)
                if matches!(error.kind.as_ref(), ErrorKind::Command(command)
                if command.code == NO_SUCH_TRANSACTION) =>
            {
                ("aborted", true)
            }
            Err(_) => ("abort_unknown", false),
        }
    } else {
        ("failed", session.abort_guarded().await.is_ok())
    };
    AttemptFailure {
        error: if abort_ok {
            error.into_adapter()
        } else {
            unavailable()
        },
        phase,
        outcome,
        code,
        retryable: conflict && abort_ok,
    }
}

fn write_conflict(error: &MongoError) -> bool {
    driver_code(error) == Some(WRITE_CONFLICT) && is_confirmed_body_retry(error)
}

fn driver_code(error: &MongoError) -> Option<i32> {
    match error.kind.as_ref() {
        ErrorKind::Command(command) => Some(command.code),
        ErrorKind::Write(WriteFailure::WriteError(write)) => Some(write.code),
        _ => None,
    }
}

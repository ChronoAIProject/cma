//! Open a session and update a member only under the member's local permit.

use super::member_admission::{admit_write, admit_writes, MemberAdmission, MemberPermit};
use super::member_session_rules::{
    member_update_retries, open_refusal, session_is_admitted, OpenRefusal, OpenWait,
    MEMBER_WRITE_TIMEOUT,
};
use super::{member_turns::waiter_is_live, remaining_ns, STORE_DEADLINE_MS};
use cma_kit_mongo::{retry::contention_backoff, transactions::driver_code};
use mongodb::{
    bson::Document, error::Error, results::UpdateResult, Client, ClientSession, Collection,
};
use tokio::time::{timeout_at, Instant};

/// Store errors that a refused member write can report.
pub trait MemberWriteError {
    fn conflict() -> Self;
    fn unavailable(reason: String) -> Self;
}

/// The caller's session guard, which keeps the permits until its session is settled.
pub trait AdmittedSession: From<ClientSession> + Send {
    type Held: Send;
    fn hold(permits: Vec<MemberPermit>, session: &Self) -> Self::Held;
}

pub enum AdmittedOpenError {
    Timeout,
    Driver(Error),
}

impl AdmittedOpenError {
    // formal: core — Report the refusal that the wait allows and keep the driver's text. | driver boundary | MongoDB supplies the error. | agent_ownership::member_session_rules::open_refusal
    fn refuse<E: MemberWriteError>(self, wait: OpenWait) -> E {
        let driver = match self {
            Self::Timeout => None,
            Self::Driver(error) => Some(error.to_string()),
        };
        match open_refusal(wait, driver) {
            OpenRefusal::Conflict => E::conflict(),
            OpenRefusal::TimedOut => E::unavailable(MEMBER_WRITE_TIMEOUT.into()),
            OpenRefusal::Driver(reason) => E::unavailable(reason),
        }
    }

    // formal: core — Report an elapsed wait as unavailable. | driver boundary | MongoDB supplies the error. | agent_ownership::member_session_rules::open_refusal
    pub fn into_store<E: MemberWriteError>(self) -> E {
        self.refuse(OpenWait::Unavailable)
    }

    // formal: core — Report an elapsed wait as a conflict that the caller can retry. | driver boundary | MongoDB supplies the error. | agent_ownership::member_session_rules::open_refusal
    pub fn into_conflict<E: MemberWriteError>(self) -> E {
        self.refuse(OpenWait::Conflict)
    }
}

/// Retry a confirmed write conflict on the member row within one store deadline.
// formal: core — Repeat only a confirmed write conflict, within the attempts and one deadline. | driver, tokio clock and backoff | MongoDB supplies the error code. | agent_ownership::member_session_rules::member_update_retries
pub async fn admit_member_update<E: MemberWriteError>(
    members: &Collection<Document>,
    admission: Option<&MemberAdmission>,
    member: &str,
    filter: Document,
    update: Document,
    operation: &'static str,
    attempts: usize,
) -> Result<UpdateResult, E> {
    let deadline = store_deadline();
    let mut last_conflict = None;
    for attempt in 0..attempts {
        if timeout_at(deadline, contention_backoff(attempt))
            .await
            .is_err()
            || !waiter_is_live(remaining_ns(deadline, Instant::now()))
        {
            break;
        }
        let _permit = admit_write(admission, member, deadline, operation)
            .await
            .map_err(|_| E::conflict())?;
        match members.update_one(filter.clone(), update.clone()).await {
            Ok(result) => return Ok(result),
            Err(error) if member_update_retries(driver_code(&error)) => {
                last_conflict = Some(error);
            }
            Err(error) => return Err(E::unavailable(error.to_string())),
        }
    }
    Err(last_conflict.map_or_else(E::conflict, |error| E::unavailable(error.to_string())))
}

// formal: no decision — Add the fixed store budget to one clock sample.
pub fn store_deadline() -> Instant {
    Instant::now() + std::time::Duration::from_millis(STORE_DEADLINE_MS)
}

// formal: core — Open the session under the permit of at most one member. | driver session and tokio timeout | The guard keeps the permits until its session is settled. | agent_ownership::member_session_rules::session_is_admitted
pub async fn admit_session<S: AdmittedSession>(
    client: &Client,
    admission: Option<&MemberAdmission>,
    member: Option<&str>,
    deadline: Instant,
    operation: &'static str,
) -> Result<(S, Option<S::Held>), AdmittedOpenError> {
    admit_session_members(client, admission, member.as_slice(), deadline, operation).await
}

// formal: core — Take the permits first, then open the session that keeps them. | driver session and tokio timeout | The guard keeps the permits until its session is settled. | agent_ownership::member_session_rules::session_is_admitted
pub async fn admit_session_members<S: AdmittedSession>(
    client: &Client,
    admission: Option<&MemberAdmission>,
    members: &[&str],
    deadline: Instant,
    operation: &'static str,
) -> Result<(S, Option<S::Held>), AdmittedOpenError> {
    let permits = admit_writes(admission, members, deadline, operation)
        .await
        .map_err(|_| AdmittedOpenError::Timeout)?;
    admit_session_with_permits(client, permits, deadline).await
}

// formal: core — Bound the session checkout by the deadline only while permits are held, and hand every permit to the session guard. | driver session and tokio timeout | The guard keeps the permits until its session is settled. | agent_ownership::member_session_rules::session_is_admitted
pub async fn admit_session_with_permits<S: AdmittedSession>(
    client: &Client,
    permits: Vec<MemberPermit>,
    deadline: Instant,
) -> Result<(S, Option<S::Held>), AdmittedOpenError> {
    let admitted = session_is_admitted(permits.len());
    let opened = if admitted {
        timeout_at(deadline, client.start_session())
            .await
            .map_err(|_| AdmittedOpenError::Timeout)?
    } else {
        client.start_session().await
    };
    let session = S::from(opened.map_err(AdmittedOpenError::Driver)?);
    let held = admitted.then(|| S::hold(permits, &session));
    Ok((session, held))
}

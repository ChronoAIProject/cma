//! Lease insertion and its source Agent fence commit together.
use super::*;
use crate::store::agent_ownership::admission::{store_deadline, AdmittedOpenError};
use crate::store::sandbox_mongo::{
    commit_transaction, is_confirmed_body_retry, start_transaction, CommitOutcome,
    TRANSACTION_ATTEMPTS,
};
use crate::store::transaction_terminal::{with_member_permit, GuardedTerminal as _};
use layer2_core::agent_ownership::PROTOCOL_VERSION;
use mongodb::ClientSession;

enum Error {
    Read(AgentReadError),
    MemberUnavailable,
    Driver(mongodb::error::Error),
}
impl From<AgentReadError> for Error {
    fn from(error: AgentReadError) -> Self {
        Self::Read(error)
    }
}
impl From<mongodb::error::Error> for Error {
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}

#[cfg(test)]
#[path = "acquisition_tests.rs"]
mod tests;

impl MongoAgentObservation {
    pub(super) async fn acquire(
        &self,
        id: &AgentId,
        created_at: &str,
        instance: &str,
        replace: Option<&AgentObservationToken>,
    ) -> Result<Document, ObservationDestinationError> {
        let deadline = store_deadline();
        for attempt in 0..TRANSACTION_ATTEMPTS {
            if attempt > 0 {
                if tokio::time::timeout_at(
                    deadline,
                    tokio::time::sleep(Duration::from_millis(10 << (attempt - 1))),
                )
                .await
                .is_err()
                    || tokio::time::Instant::now() >= deadline
                {
                    return Err(unavailable("observation acquisition contention").into());
                }
                // A concurrent winner saves another source write only if its
                // custody is usable. An unexpired row alone proves no placement.
                if let Some(row) = self
                    .leases
                    .find_one(doc! {
                        "_id": id.as_str(), "$expr":{"$gt":["$expires_at","$$NOW"]},
                    })
                    .await
                    .map_err(unavailable)?
                {
                    let winner = lease::read(&row)?;
                    let membership = self.observation_membership().await?;
                    if winner.token.created_at != created_at {
                        return Err(unavailable("read custody incarnation changed").into());
                    }
                    if winner.expires > membership.now_ms
                        && lease::serving_member(&winner.token.instance_id, &membership).is_some()
                    {
                        return Ok(row);
                    }
                }
            }
            let takeover_members: [&str; 2];
            let admitted_members: &[&str] = match replace {
                Some(replaced) => {
                    takeover_members = [replaced.instance_id.as_str(), instance];
                    &takeover_members
                }
                None => &[],
            };
            let (mut session, admission) = self
                .source
                .open_admitted_session_for_members(
                    admitted_members,
                    deadline,
                    "observation_acquire",
                )
                .await
                .map_err(|error| match error {
                    AdmittedOpenError::Timeout => unavailable("observation acquisition contention"),
                    AdmittedOpenError::Driver(error) => unavailable(error),
                })?;
            let outcome = with_member_permit(admission, async {
                start_transaction(&mut session).await.map_err(unavailable)?;
                let row = match self
                    .acquire_in_session(id, created_at, instance, replace, &mut session)
                    .await
                {
                    Ok(row) => row,
                    Err(error) => {
                        let confirmed_abort = matches!(
                            &error,
                            Error::Driver(driver) if is_confirmed_body_retry(driver)
                        );
                        if session.abort_guarded().await.is_err() {
                            tracing::warn!("observation acquisition abort was not acknowledged");
                        }
                        // A server-confirmed body abort can make abortTransaction
                        // return NoSuchTransaction. The body reply permits retry.
                        if confirmed_abort {
                            return Ok(None);
                        }
                        return match error {
                            Error::Driver(error) => Err(unavailable(error).into()),
                            Error::Read(error) => Err(error.into()),
                            Error::MemberUnavailable => {
                                Err(ObservationDestinationError::MemberUnavailable)
                            }
                        };
                    }
                };
                match commit_transaction(&mut session).await {
                    CommitOutcome::Committed => Ok(Some(row)),
                    CommitOutcome::Retry(_) => Ok(None),
                    CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
                        Err(unavailable(error).into())
                    }
                }
            })
            .await?;
            if let Some(row) = outcome {
                return Ok(row);
            }
        }
        Err(unavailable("observation acquisition contention").into())
    }

    async fn acquire_in_session(
        &self,
        id: &AgentId,
        created_at: &str,
        instance: &str,
        replace: Option<&AgentObservationToken>,
        session: &mut ClientSession,
    ) -> Result<Document, Error> {
        // Open the snapshot with a read so a cancelled first command cannot
        // strand a source or shared member write lock.
        let mut rows = self
            .leases
            .aggregate([
                doc! {"$match": {"_id": id.as_str()}},
                doc! {"$set": {"lease_is_live": {"$gt": ["$expires_at", "$$NOW"]}}},
            ])
            .session(&mut *session)
            .await?;
        let existing = rows.next(&mut *session).await.transpose()?;
        // Cleanup removes the Agent before its observer. This write conflicts
        // with source deletion, so a transaction with an old snapshot cannot
        // commit a new observer after cleanup has passed it.
        let source = self
            .source
            .agents
            .find_one_and_update(
                doc! {"_id": id.as_str(), "record.created_at": created_at},
                doc! {"$inc":{"resource_share_guard":1_i64}},
            )
            .session(&mut *session)
            .await?
            .ok_or_else(|| Error::Read(unavailable("observation source absent or replaced")))?;
        crate::store::agents::read_agent(&source)
            .map_err(|error| Error::Read(unavailable(error)))?;
        let current = match existing {
            Some(row) => row,
            None if replace.is_some() => return Err(unavailable("read custody disappeared").into()),
            None => {
                let mut empty = doc! {
                    "_id": id.as_str(), "document_schema_version": 1_i64,
                    "created_at": created_at, "instance_id": instance, "epoch": 0_i64,
                    "expires_at": mongodb::bson::DateTime::from_millis(0),
                    "next_refresh_at": mongodb::bson::DateTime::from_millis(0), "round": ""
                };
                self.leases
                    .insert_one(&empty)
                    .session(&mut *session)
                    .await?;
                empty.insert("lease_is_live", false);
                empty
            }
        };
        let token = lease::read(&current)?.token;
        if token.created_at != created_at || token.epoch >= i64::MAX as u64 {
            return Err(unavailable("read custody incarnation or epoch changed").into());
        }
        let takeover = match current.get_bool("lease_is_live").map_err(unavailable)? {
            true if replace == Some(&token) => {
                match self.member_serving(&token.instance_id, session).await? {
                    Some(true) => return Ok(current),
                    Some(false) => {
                        self.fence_member(&token.instance_id, false, session)
                            .await?
                    }
                    // Registration is single-use per process incarnation. A
                    // restarted process cannot recreate the missing member.
                    None => {}
                }
                true
            }
            true => return Ok(current),
            false => false,
        };
        // Early takeover needs to serialize with both members. Ordinary
        // acquisition already has a per-Agent fence and rechecks membership
        // before routing. Writing the member here couples every cold Agent
        // on the same replica to a single transaction lock.
        if takeover {
            self.fence_member(instance, true, session).await?;
        } else if self.member_serving(instance, session).await? != Some(true) {
            return Err(Error::MemberUnavailable);
        }
        let mut filter = lease::filter(&token)?;
        let next_refresh_fits = doc! {"$lte": ["$next_refresh_at", {"$add": ["$$NOW", LEASE_MS]}]};
        let cadence = if takeover {
            next_refresh_fits
        } else {
            doc! {"$and": [next_refresh_fits, doc! {"$lte": ["$expires_at", "$$NOW"]}]}
        };
        filter.insert("$expr", cadence);
        self.leases.find_one_and_update(
            filter,
            vec![doc! {"$set": {
                "document_schema_version": 1_i64,
                "created_at": created_at,
                "instance_id": instance,
                "epoch": {"$add": [{"$ifNull": ["$epoch", 0_i64]}, 1_i64]},
                "expires_at": {"$add": ["$$NOW", LEASE_MS]},
                "next_refresh_at": {"$max": [{"$ifNull": ["$next_refresh_at", "$$NOW"]}, {"$add": ["$$NOW", 1000_i64]}]},
                "round": "",
            }}],
        ).return_document(mongodb::options::ReturnDocument::After).session(session).await?
            .ok_or_else(|| unavailable("observation acquisition changed").into())
    }

    async fn member_serving(
        &self,
        instance: &str,
        session: &mut ClientSession,
    ) -> Result<Option<bool>, Error> {
        let mut rows = self
            .members
            .aggregate([
                doc! {"$match": {"_id": instance}},
                doc! {"$set": {"member_is_live": {"$gt": ["$expires_at", "$$NOW"]}}},
            ])
            .session(&mut *session)
            .await?;
        let Some(row) = rows.next(session).await.transpose()? else {
            return Ok(None);
        };
        let member = crate::store::agent_ownership::member_from(&row).map_err(unavailable)?;
        if member.protocol != PROTOCOL_VERSION {
            return Err(unavailable("incompatible observation member").into());
        }
        Ok(Some(
            row.get_bool("member_is_live").map_err(unavailable)? && !member.draining,
        ))
    }

    async fn fence_member(
        &self,
        instance: &str,
        serving: bool,
        session: &mut ClientSession,
    ) -> Result<(), Error> {
        if self.member_serving(instance, session).await? != Some(serving) {
            return Err(Error::MemberUnavailable);
        }
        let predicate = if serving {
            doc! {"$and": [
                {"$eq": ["$draining", false]}, {"$gt": ["$expires_at", "$$NOW"]}
            ]}
        } else {
            doc! {"$or": [
                {"$eq": ["$draining", true]}, {"$lte": ["$expires_at", "$$NOW"]}
            ]}
        };
        let operation = if serving {
            "observation_takeover_destination"
        } else {
            "observation_takeover_source"
        };
        let trace = crate::store::member_write_diagnostics::MemberWrite::start(
            operation,
            instance,
            None,
            None,
            Some(session.id()),
        );
        let written = trace.observe(self
            .members
            .update_one(
                doc! {"_id": instance, "protocol": i64::from(PROTOCOL_VERSION), "$expr": predicate},
                doc! {"$inc": {"effect_revision": 1_i64}},
            )
            .session(session))
            .await?;
        if written.matched_count != 1 {
            return Err(Error::MemberUnavailable);
        }
        Ok(())
    }
}

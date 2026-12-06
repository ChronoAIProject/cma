use super::*;
use crate::store::{
    agent_ownership::admission::{admit_session, AdmittedOpenError},
    contention::backoff,
    member_write_diagnostics::{driver_code, MemberWrite},
    transaction_terminal::with_member_permit,
};
use mongodb::options::ReturnDocument;
use tokio::time::timeout_at;

impl MongoAgentObservation {
    /// Allocate the next monotonic refresh round on this replica's member row.
    /// Routes through the local member write admission gate when enabled and
    /// retries confirmed WriteConflict (112) aborts within the caller's deadline.
    pub(super) async fn allocate_refresh_round(
        &self,
        deadline: Instant,
    ) -> Result<i64, AgentReadError> {
        let member = &self.coordinator.instance_id;
        let ownership = self
            .source
            .agent_ownership
            .as_deref()
            .filter(|ownership| ownership.uses_member_admission(member));
        let filter = doc! {
            "_id": member, "draining": false, "protocol": i64::from(PROTOCOL_VERSION),
            "$expr": {"$gt": ["$expires_at", "$$NOW"]},
        };
        let update = doc! {"$inc": {"observation_refresh_round": 1_i64}};
        let mut attempt = 0usize;
        loop {
            if timeout_at(deadline, backoff(attempt)).await.is_err() || Instant::now() >= deadline {
                return Err(unavailable("observation refresh round timed out"));
            }
            let result = if ownership.is_some() {
                let (mut session, admission) = admit_session(
                    &self.source.client,
                    ownership,
                    Some(member.as_str()),
                    deadline,
                    "observation_refresh",
                )
                .await
                .map_err(|error| match error {
                    AdmittedOpenError::Timeout => {
                        unavailable("observation member write admission timed out")
                    }
                    AdmittedOpenError::Driver(error) => unavailable(error),
                })?;
                with_member_permit(admission, async {
                    let trace = MemberWrite::start(
                        "observation_refresh",
                        member,
                        None,
                        None,
                        Some(session.id()),
                    );
                    trace
                        .observe_match(
                            self.members
                                .find_one_and_update(filter.clone(), update.clone())
                                .return_document(ReturnDocument::After)
                                .session(&mut session),
                            |row| u64::from(row.is_some()),
                        )
                        .await
                })
                .await
            } else {
                MemberWrite::start("observation_refresh", member, None, None, None)
                    .observe_match(
                        self.members
                            .find_one_and_update(filter.clone(), update.clone())
                            .return_document(ReturnDocument::After),
                        |row| u64::from(row.is_some()),
                    )
                    .await
            };
            match result {
                Ok(row) => {
                    return row
                        .ok_or_else(|| unavailable("observation member has expired"))?
                        .get_i64("observation_refresh_round")
                        .map_err(unavailable);
                }
                Err(error) if driver_code(&error) == Some(112) => {
                    tracing::debug!(
                        attempt,
                        "Retryable observation refresh round hit MongoDB WriteConflict (112)"
                    );
                    attempt += 1;
                }
                Err(error) => return Err(unavailable(error)),
            }
        }
    }
}

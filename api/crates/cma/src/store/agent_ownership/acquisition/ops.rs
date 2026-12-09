use super::*;

impl MongoAgentOwnership {
    pub(super) async fn renew_attempt(
        &self,
        diagnostic: &mut RenewalDiagnostic<'_>,
        session: &mut ClientSession,
    ) -> Result<Option<OwnershipLease>, AttemptError> {
        let token = diagnostic.token();
        let id = &token.instance_id;
        diagnostic.phase("read_member");
        self.open_with_read(id, session).await?;
        diagnostic.phase("fence_member");
        // Writing the member row conflicts with drain and prevents renewing an
        // owner from a stale snapshot of membership.
        let trace = MemberWrite::start("renew", id, None, Some(token), Some(session.id()));
        let member = trace
            .observe(
                self.members
                    .update_one(
                        doc! {
                            "_id": id, "draining": false,
                            "protocol": i64::from(PROTOCOL_VERSION),
                            "$expr": {"$gt": ["$expires_at", "$$NOW"]},
                        },
                        doc! {"$inc": {"renewal_revision": 1_i64}},
                    )
                    .session(&mut *session),
            )
            .await?;
        if member.matched_count != 1 {
            return Err(OwnershipError::Stale.into());
        }
        diagnostic.phase("renew_owner");
        let row = self
            .owners
            .find_one_and_update(
                token_filter(token)?,
                vec![doc! {"$set": {
                    "expires_at": {"$add": ["$$NOW", DEFAULT_LEASE_MS as i64]},
                }}],
            )
            .return_document(ReturnDocument::After)
            .session(&mut *session)
            .await?
            .ok_or(OwnershipError::Stale)?;
        Ok(Some(owner_from(&row)?))
    }

    pub(super) async fn release_attempt(
        &self,
        token: &OwnershipToken,
        session: &mut ClientSession,
    ) -> Result<Option<OwnershipLease>, AttemptError> {
        self.open_with_read(&token.instance_id, session).await?;
        let mut filter = token_filter(token)?;
        // An expired exact token can release its accounting too; a successor's
        // epoch never matches. Repeated/ambiguous releases are idempotent.
        filter.remove("$expr");
        let released = self
            .owners
            .update_one(
                filter,
                doc! {"$set": {
                    "instance_id": mongodb::bson::Bson::Null,
                    "expires_at": mongodb::bson::DateTime::from_millis(0),
                }},
            )
            .session(&mut *session)
            .await?;
        if released.matched_count == 1 {
            self.decrement("release", &token.instance_id, session)
                .await?;
        }
        Ok(None)
    }

    pub(super) async fn decrement(
        &self,
        operation: &'static str,
        instance: &str,
        session: &mut ClientSession,
    ) -> Result<(), AttemptError> {
        let trace = MemberWrite::start(operation, instance, None, None, Some(session.id()));
        trace
            .observe(
                self.members
                    .update_one(
                        doc! {"_id": instance, "owned_agents": {"$gt": 0_i64}},
                        doc! {"$inc": {"owned_agents": -1_i64}},
                    )
                    .session(session),
            )
            .await?;
        Ok(())
    }
}

pub(super) fn acquisition_outcome(result: &mongodb::error::Result<Option<Document>>) -> CasOutcome {
    use mongodb::error::{ErrorKind, WriteFailure};
    match result {
        Ok(Some(_)) => CasOutcome::Applied,
        Ok(None) => CasOutcome::StaleFence,
        Err(error) => match error.kind.as_ref() {
            ErrorKind::Command(failure) if failure.code == 112 => CasOutcome::WriteConflict,
            ErrorKind::Write(WriteFailure::WriteError(failure)) if failure.code == 112 => {
                CasOutcome::WriteConflict
            }
            ErrorKind::Io(_) | ErrorKind::Write(WriteFailure::WriteConcernError(_)) => {
                CasOutcome::Unknown
            }
            _ => CasOutcome::Other,
        },
    }
}

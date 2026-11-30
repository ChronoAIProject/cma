use super::*;
use crate::store::member_write_diagnostics::MemberWrite;
use crate::store::transaction_terminal::{with_member_permit, AdmittedTransaction};
use layer2_core::agent_ownership::STORE_DEADLINE_MS;
use std::time::Duration;
use tokio::time::{timeout_at, Instant};

impl MongoAgentOwnership {
    pub(super) async fn server_now(&self) -> Result<i64, OwnershipError> {
        self.server_now_with(unavailable).await
    }

    async fn server_now_with(
        &self,
        map_error: impl FnOnce(mongodb::error::Error) -> OwnershipError,
    ) -> Result<i64, OwnershipError> {
        self.database
            .run_command(doc! {"hello": 1})
            .await
            .map_err(map_error)?
            .get_datetime("localTime")
            .map(|time| time.timestamp_millis())
            .map_err(invalid)
    }

    pub(super) async fn current_membership(&self) -> Result<Membership, OwnershipError> {
        let now_ms = self.server_now().await?;
        let rows: Vec<Document> = self
            .members
            .find(doc! {"$expr": {"$gt": ["$expires_at", "$$NOW"]}})
            .await
            .map_err(unavailable)?
            .try_collect()
            .await
            .map_err(unavailable)?;
        let mut members = Vec::with_capacity(rows.len());
        for row in &rows {
            match member_from(row) {
                Ok(member) => members.push(member),
                Err(OwnershipError::Invalid(_)) if self.startup_document_containment => {
                    // A malformed relay is never selected, but its identifiable
                    // live protocol still participates in the compatibility fence.
                    let protocol = row
                        .get_i64("protocol")
                        .ok()
                        .or_else(|| row.get_i32("protocol").ok().map(i64::from));
                    if protocol.is_some_and(|version| version != i64::from(PROTOCOL_VERSION)) {
                        return Err(OwnershipError::IncompatibleProtocol);
                    }
                    crate::store::schema::log_held_document(MEMBERS, row.get("_id"));
                }
                Err(error) => return Err(error),
            }
        }
        let membership = Membership { now_ms, members };
        membership.require_compatible()?;
        Ok(membership)
    }

    pub(super) async fn register_member(
        &self,
        member: Member,
    ) -> Result<Membership, OwnershipError> {
        records::validate_member(&member)?;
        if member.protocol != PROTOCOL_VERSION {
            return Err(OwnershipError::IncompatibleProtocol);
        }
        // Registration is single-use. An ambiguous response requires a fresh
        // process identity; a later restart cannot revive the old incarnation.
        let expires_at = self
            .server_now_with(|error| {
                // This read is before any registration write. An unavailable
                // insert or heartbeat may have committed and is left unclassified.
                crate::startup::observe_mongo_startup_error(&error);
                unavailable(error)
            })
            .await?
            .checked_add(DEFAULT_LEASE_MS as i64)
            .ok_or_else(|| invalid("membership time overflow"))?;
        self.members
            .insert_one(doc! {
                "_id": &member.instance_id, "document_schema_version": 1_i64,
                "protocol": i64::from(member.protocol),
                "relay_address": &member.relay_address,
                "draining": false, "owned_agents": 0_i64,
                "max_owned_agents": i64::from(member.max_owned_agents),
                "expires_at": mongodb::bson::DateTime::from_millis(expires_at),
            })
            .await
            .map_err(unavailable)?;
        self.heartbeat_member(&member.instance_id, false).await
    }

    pub(super) async fn heartbeat_member(
        &self,
        instance_id: &str,
        draining: bool,
    ) -> Result<Membership, OwnershipError> {
        let mut filter = doc! {
            "_id": instance_id, "protocol": i64::from(PROTOCOL_VERSION),
            "$expr": {"$gt": ["$expires_at", "$$NOW"]},
        };
        if !draining {
            filter.insert("draining", false);
        }
        let change = vec![doc! {"$set": {
            "expires_at": {"$add": ["$$NOW", DEFAULT_LEASE_MS as i64]},
            "draining": draining,
        }}];
        let operation = if draining { "drain" } else { "heartbeat" };
        let updated = if self.uses_member_admission(instance_id) {
            let deadline = Instant::now() + Duration::from_millis(STORE_DEADLINE_MS);
            timeout_at(deadline, async {
                let permit = self
                    .admit_member_write(instance_id, deadline, operation)
                    .await
                    .map_err(unavailable)?;
                let mut session = self.client.start_session().await.map_err(unavailable)?;
                with_member_permit(
                    permit.map(|permit| AdmittedTransaction::new(permit, &session)),
                    async {
                        let trace = MemberWrite::start(
                            operation,
                            instance_id,
                            None,
                            None,
                            Some(session.id()),
                        );
                        trace
                            .observe(
                                self.members
                                    .update_one(filter, change)
                                    .session(&mut session),
                            )
                            .await
                    },
                )
                .await
                .map_err(unavailable)
            })
            .await
            .map_err(unavailable)??
        } else {
            MemberWrite::start(operation, instance_id, None, None, None)
                .observe(self.members.update_one(filter, change))
                .await
                .map_err(unavailable)?
        };
        if updated.matched_count != 1 {
            return Err(OwnershipError::Stale);
        }
        self.membership().await
    }
}

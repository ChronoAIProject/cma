use super::settlement::{settle_commit, settle_failure};
use super::*;
use crate::agent_ownership::{
    acquisition_ops::owner_write_matched,
    acquisition_rules::{protocol_is_current, AttemptStep},
    heartbeat_diagnostics::HeartbeatAttempt,
    incarnation::{claim_process_incarnation, IncarnationClaim},
    member_session_rules::member_update_retries,
    member_store_rules::{
        heartbeat_budget_ms, heartbeat_has_ended, heartbeat_match, heartbeat_read_ns,
        live_remaining_ms, member_expiry, member_serves, owned_lease_ms, readback_expiry,
        renewal_proof, unreadable_member, write_ends_first, HeartbeatMatch, HeartbeatValue,
        MemberExpiry, RenewalProof, UnreadableMember,
    },
    member_turns::waiter_is_live,
    membership_lifecycle::prior_incarnation_write,
    remaining_ns,
    store_renewal_rules::lease_end_ms,
};
use mongodb::bson::Bson;
use mongodb::error::{Error, ErrorKind, WriteConcernError, WriteFailure};
use mongodb::options::{ReadConcern, ReadPreference};
use tokio::time::timeout_at;

enum HeartbeatWrite {
    Miss,
    Applied,
    Readback(i64),
}

impl<S: OwnershipSession> MongoAgentOwnership<S> {
    // formal: no decision — Read the server's clock.
    pub async fn server_now(&self) -> Result<i64, OwnershipError> {
        self.server_now_with(unavailable).await
    }

    // formal: no decision — Read the server's clock and map a failed read by the caller's function.
    async fn server_now_with(
        &self,
        map_error: impl FnOnce(mongodb::error::Error) -> OwnershipError,
    ) -> Result<i64, OwnershipError> {
        self.database
            .run_command(doc! {"hello": 1})
            .await
            .map_err(map_error)
            .and_then(|reply| {
                reply
                    .get_datetime("localTime")
                    .map(|time| time.timestamp_millis())
                    .map_err(invalid)
            })
    }

    // formal: core — Read the live members at one server time without an earlier proof. | MongoDB driver | One majority read supplies the rows and the server time. | agent_ownership::member_store_rules::unreadable_member
    pub async fn current_membership(&self) -> Result<Membership, OwnershipError> {
        self.read_membership(None).await
    }

    // formal: core — Keep, skip or refuse an unreadable member row. | MongoDB driver | One majority read supplies the rows and the server time. | agent_ownership::member_store_rules::unreadable_member
    async fn read_membership(
        &self,
        proof: Option<(&mut ClientSession, Duration)>,
    ) -> Result<Membership, OwnershipError> {
        let query = self
            .members
            .find(doc! {"$expr": {"$gt": ["$expires_at", "$$NOW"]}})
            .projection(doc! {"_id": 0, "member": "$$ROOT", "server_now": "$$NOW"})
            .hint(mongodb::options::Hint::Name("_id_".into()))
            .read_concern(ReadConcern::majority())
            .selection_criteria(ReadPreference::Primary.into());
        let rows: Vec<Document> = match proof {
            Some((session, remaining)) => {
                query
                    .max_time(remaining)
                    .session(&mut *session)
                    .await
                    .map_err(unavailable)?
                    .stream(session)
                    .try_collect()
                    .await
            }
            None => query.await.map_err(unavailable)?.try_collect().await,
        }
        .map_err(unavailable)?;
        // Use the same server clock as the live-member predicate. An empty
        // view has no projected timestamp and still needs a store clock.
        let now_ms = match rows.first() {
            Some(row) => row
                .get_datetime("server_now")
                .map_err(invalid)?
                .timestamp_millis(),
            None => self.server_now().await?,
        };
        let mut members = Vec::with_capacity(rows.len());
        for row in &rows {
            let row = row.get_document("member").map_err(invalid)?;
            match records::member_from(row, S::require_version) {
                Ok(member) => members.push(member),
                Err(error @ OwnershipError::Invalid(_)) => {
                    // A malformed relay is never selected, but its identifiable
                    // live protocol still participates in the compatibility fence.
                    let protocol = row
                        .get_i64("protocol")
                        .ok()
                        .or_else(|| row.get_i32("protocol").ok().map(i64::from));
                    match unreadable_member(self.startup_document_containment, protocol) {
                        UnreadableMember::Refuse => return Err(error),
                        UnreadableMember::Incompatible => {
                            return Err(OwnershipError::IncompatibleProtocol)
                        }
                        UnreadableMember::Hold => S::hold_corrupt_row(MEMBERS, row.get("_id")),
                    }
                }
                Err(error) => return Err(error),
            }
        }
        let membership = Membership { now_ms, members };
        membership.require_compatible()?;
        Ok(membership)
    }

    // formal: no decision — Watch the inserts, deletes, drains and terminations of members.
    pub async fn watch_membership_transitions(
        &self,
    ) -> Result<
        mongodb::change_stream::ChangeStream<
            mongodb::change_stream::event::ChangeStreamEvent<Document>,
        >,
        OwnershipError,
    > {
        self.members
            .watch()
            .pipeline([doc! {
                "$match": {
                    "$or": [
                        { "operationType": "insert" },
                        { "operationType": "delete" },
                        { "updateDescription.updatedFields.draining": true },
                        {
                            "updateDescription.updatedFields.terminated_by_incarnation": {
                                "$exists": true
                            }
                        },
                    ]
                }
            }])
            .await
            .map_err(unavailable)
    }

    // formal: core — Confirm the expiry of the exact member at one server time. | MongoDB driver | The driver supplies the row. | agent_ownership::member_store_rules::member_expiry
    pub(super) async fn inspect_member_expiry(
        &self,
        instance_id: &str,
    ) -> Result<bool, OwnershipError> {
        let row = self
            .members
            .find_one(doc! {"_id": instance_id})
            .projection(doc! {"_id": 0, "member": "$$ROOT", "server_now": "$$NOW"})
            .selection_criteria(ReadPreference::Primary.into())
            .read_concern(ReadConcern::majority())
            .max_time(Duration::from_millis(STORE_DEADLINE_MS))
            .await
            .map_err(unavailable)?;
        if let Some(row) = row {
            let member = records::member_from(
                row.get_document("member").map_err(invalid)?,
                S::require_version,
            )?;
            let server_now = row.get_datetime("server_now").map_err(invalid)?;
            match member_expiry(
                instance_id,
                &member.instance_id,
                member.protocol,
                member.expires_at_ms,
                server_now.timestamp_millis(),
            ) {
                MemberExpiry::WrongMember => {
                    return Err(invalid("unexpected member identity in expiry proof"))
                }
                MemberExpiry::Incompatible => return Err(OwnershipError::IncompatibleProtocol),
                MemberExpiry::Live => return Ok(false),
                MemberExpiry::Expired => {}
            }
        }
        self.current_membership().await?;
        Ok(true)
    }

    // formal: core — Insert the member row once and require it in the live membership. | MongoDB driver and tokio clock | The unique row id refuses a second registration. A success ends the loop; only the code of a refused write is passed forward to the retry rule. | agent_ownership::member_store_rules::member_serves
    pub(super) async fn register_member(
        &self,
        member: Member,
    ) -> Result<Membership, OwnershipError> {
        records::validate_member(&member)?;
        if !protocol_is_current(i64::from(member.protocol)) {
            return Err(OwnershipError::IncompatibleProtocol);
        }
        // Registration is single-use. An ambiguous response requires a fresh
        // process identity; a later restart cannot revive the old incarnation.
        let now_ms = self
            .server_now_with(|error| {
                // This read is before any registration write. An unavailable
                // insert or heartbeat may have committed and is left unclassified.
                S::observe_startup_error(&error);
                unavailable(error)
            })
            .await?;
        let expires_at = lease_end_ms(now_ms, MEMBER_LEASE_MS)
            .ok_or_else(|| invalid("membership time overflow"))?;
        let incarnation =
            claim_process_incarnation(&member.instance_id, S::configure_incarnation_lock);
        let mut row = doc! {
            "_id": &member.instance_id, "document_schema_version": 1_i64,
            "protocol": i64::from(member.protocol),
            "relay_address": &member.relay_address,
            "draining": false, "owned_agents": 0_i64,
            "max_owned_agents": i64::from(member.max_owned_agents),
            "expires_at": mongodb::bson::DateTime::from_millis(expires_at),
        };
        if let IncarnationClaim::Acquired(ref claim) = incarnation {
            row.insert("pod_uid", &claim.pod_uid);
            row.insert("container_incarnation", &claim.container_incarnation);
        }
        let mut target_members = vec![member.instance_id.as_str()];
        let prior_target = match &incarnation {
            IncarnationClaim::Acquired(claim) => claim.prior.as_ref().map(|prior| {
                target_members.push(prior.instance_id.as_str());
                (
                    claim.pod_uid.as_str(),
                    claim.container_incarnation.as_str(),
                    prior.instance_id.as_str(),
                    prior.container_incarnation.as_str(),
                )
            }),
            IncarnationClaim::Unavailable => None,
        };
        // Supersede a proved-terminated prior incarnation first so surviving replicas
        // observe its departure before this restarted pod enters the active ring.
        let mut superseded_prior = false;
        if let Some((pod_uid, _, prior_id, prior_incarnation)) = prior_target {
            let (filter, update) = prior_incarnation_write(
                &member.instance_id,
                pod_uid,
                prior_id,
                prior_incarnation,
                now_ms,
            );
            superseded_prior = self
                .close_member(prior_id, filter, update.into(), "register_expire_prior")
                .await?;
            if superseded_prior {
                tokio::time::sleep(Duration::from_millis(400)).await;
                if let Ok(fresh_now) = self.server_now().await {
                    if let Some(fresh_exp) = lease_end_ms(fresh_now, MEMBER_LEASE_MS) {
                        row.insert(
                            "expires_at",
                            mongodb::bson::DateTime::from_millis(fresh_exp),
                        );
                    }
                }
            }
        }
        let deadline = Instant::now() + Duration::from_millis(STORE_DEADLINE_MS);
        let mut attempt = 0usize;
        loop {
            if timeout_at(deadline, contention_backoff(attempt))
                .await
                .is_err()
                || Instant::now() >= deadline
            {
                return Err(unavailable("member registration timed out"));
            }
            let permits = self
                .admit_member_writes(&[member.instance_id.as_str()], deadline, "register")
                .await
                .map_err(unavailable)?;
            let session = timeout_at(deadline, self.client.start_session())
                .await
                .map_err(unavailable)?
                .map_err(unavailable)?;
            let mut session = S::from(session);
            let admission = (!permits.is_empty()).then(|| S::hold(permits, &session));
            let step = S::run(
                admission,
                async {
                    let write = MemberWrite {
                        operation: "register",
                        member: &member.instance_id,
                        prior_member: None,
                        owner: None,
                    };
                    let trace = S::trace_write(write, session.id());
                    let insert = self.members.insert_one(row.clone()).session(&mut *session);
                    S::observe_write(trace, insert, |_| 1).await?;
                    Ok::<(), Error>(())
                },
                |_| true,
            )
            .await;
            match step {
                Ok(()) => break,
                Err(error) if member_update_retries(driver_code(&error)) => attempt += 1,
                Err(error) => return Err(unavailable(error)),
            }
        }
        if let Some((pod_uid, current_incarnation, prior_id, prior_incarnation)) =
            prior_target.filter(|_| superseded_prior)
        {
            tracing::info!(
                instance_id = %member.instance_id,
                prior_instance_id = %prior_id,
                pod_uid = %pod_uid,
                prior_incarnation = %prior_incarnation,
                current_incarnation = %current_incarnation,
                "superseded proved-terminated prior AM container incarnation"
            );
        }
        let membership = self.current_membership().await?;
        let mut registered = false;
        for row in &membership.members {
            registered |= row.instance_id == member.instance_id
                && member_serves(row.draining, row.expires_at_ms, membership.now_ms);
        }
        if !registered {
            return Err(OwnershipError::Stale);
        }
        Ok(membership)
    }

    // formal: core — Report a withdrawal only after its transaction committed. | MongoDB driver | The kit tells a known abort from an unknown commit. | agent_ownership::acquisition_rules::attempt_step
    pub(super) async fn drain_member(
        &self,
        instance_id: &str,
    ) -> Result<Membership, OwnershipError> {
        let (filter, change) = member_update(instance_id, true);
        if !self
            .close_member(instance_id, filter, change.into(), "drain")
            .await?
        {
            self.validate_member_expiry(instance_id).await?;
            return Err(OwnershipError::Stale);
        }
        self.membership().await
    }

    // Serialize a rare withdrawal with every owned Agent. Normal effects
    // already write their exact owner, so they need not lock the heartbeat.
    // formal: core — Close the member and touch each of its owners in one transaction, and repeat only a known abort. | MongoDB driver | The kit tells a known abort from an unknown commit. | agent_ownership::acquisition_rules::attempt_step
    async fn close_member(
        &self,
        instance: &str,
        filter: Document,
        change: mongodb::options::UpdateModifications,
        operation: &'static str,
    ) -> Result<bool, OwnershipError> {
        let deadline = Instant::now() + Duration::from_millis(STORE_DEADLINE_MS);
        let mut attempt = 0;
        loop {
            if timeout_at(deadline, contention_backoff(attempt))
                .await
                .is_err()
                || Instant::now() >= deadline
            {
                return Err(unavailable("member withdrawal timed out"));
            }
            let permit = self
                .admit_member_write(instance, deadline, operation)
                .await
                .map_err(unavailable)?;
            let session = timeout_at(deadline, self.client.start_session())
                .await
                .map_err(unavailable)?
                .map_err(unavailable)?;
            let mut session = S::from(session);
            let admission = permit.map(|permit| S::hold(vec![permit], &session));
            let result = S::run(
                admission,
                async {
                    S::start(&mut session).await?;
                    let staged = async {
                        self.open_with_read(instance, &mut session).await?;
                        let write = MemberWrite {
                            operation,
                            member: instance,
                            prior_member: None,
                            owner: None,
                        };
                        let trace = S::trace_write(write, session.id());
                        let close = self
                            .members
                            .update_one(filter.clone(), change.clone())
                            .session(&mut *session);
                        let closed =
                            S::observe_write(trace, close, |result| result.matched_count).await?;
                        if !owner_write_matched(closed.matched_count) {
                            return Ok::<_, Error>(false);
                        }
                        self.owners
                            .update_many(
                                doc! {"instance_id": instance},
                                doc! {"$inc": {"effect_revision": 1_i64}},
                            )
                            .session(&mut *session)
                            .await?;
                        Ok(true)
                    }
                    .await;
                    match staged {
                        Ok(true) => Ok(Some(S::commit(&mut session).await)),
                        Ok(false) => {
                            S::abort(&mut session).await?;
                            Ok(None)
                        }
                        Err(error) => {
                            let _ = S::abort(&mut session).await;
                            Err(error)
                        }
                    }
                },
                |_| true,
            )
            .await;
            match result {
                Ok(None) => return Ok(false),
                Ok(Some(commit)) => match settle_commit(commit) {
                    AttemptStep::Finish => return Ok(true),
                    AttemptStep::Unavailable(error) => return Err(unavailable(error)),
                    AttemptStep::Repeat(_) => {}
                },
                Err(error) => {
                    settle_failure(error).map_err(unavailable)?;
                }
            }
            attempt += 1;
        }
    }

    // formal: core — End the write with the call at the latest, and use the heartbeat client if one is configured. | tokio clock | One clock sample compares both cutoffs. | agent_ownership::member_store_rules::write_ends_first
    pub(super) async fn heartbeat_on_its_client(
        &self,
        instance_id: &str,
        write_until: Instant,
        read_until: Instant,
    ) -> Result<(Instant, Membership), HeartbeatError> {
        let now = Instant::now();
        let write_first = write_ends_first(
            remaining_ns(write_until, now),
            remaining_ns(read_until, now),
        );
        let write_until = if write_first { write_until } else { read_until };
        match &self.heartbeat_client {
            Some(client) => {
                let store = self.with_client(client);
                store
                    .bounded_heartbeat(instance_id, write_until, read_until)
                    .await
            }
            None => {
                self.bounded_heartbeat(instance_id, write_until, read_until)
                    .await
            }
        }
    }

    // formal: core — Read the remaining lease of the live member and of its exact owner and return the shorter one. | MongoDB driver | The server subtracts its own clock. | agent_ownership::member_store_rules::owned_lease_ms
    pub(super) async fn owner_lease_remaining_ms(
        &self,
        token: &OwnershipToken,
    ) -> Result<u64, OwnershipError> {
        let member = stored_remaining_ms(
            &self.members,
            doc! {
                "_id": &token.instance_id, "draining": false,
                "protocol": i64::from(PROTOCOL_VERSION),
                "$expr": {"$gt": ["$expires_at", "$$NOW"]},
            },
        )
        .await?;
        let owner = stored_remaining_ms(&self.owners, token_filter(token)?).await?;
        Ok(owned_lease_ms(member, owner))
    }

    // formal: core — Return the sample only while the read deadline is still ahead. | MongoDB driver and tokio clock | The timeout bounds the wait itself. | agent_ownership::member_turns::waiter_is_live
    pub(super) async fn bounded_heartbeat(
        &self,
        instance_id: &str,
        write_until: Instant,
        read_until: Instant,
    ) -> Result<(Instant, Membership), HeartbeatError> {
        let mut attempt = HeartbeatAttempt::new(write_until);
        let settled = timeout_at(
            read_until,
            self.settled_heartbeat(instance_id, write_until, read_until, &mut attempt),
        )
        .await;
        let in_time = waiter_is_live(remaining_ns(read_until, Instant::now()));
        let result = match settled {
            Ok(Err(error)) => Err(error),
            Ok(Ok(sample)) if in_time => Ok(sample),
            _ => Err(HeartbeatError::Deadline),
        };
        attempt.finish(result.as_ref().err());
        result
    }

    // formal: core — Read the membership back only while the write deadline is still ahead. | MongoDB driver and tokio clock | The timeout bounds the wait itself. | agent_ownership::member_turns::waiter_is_live
    async fn settled_heartbeat(
        &self,
        instance_id: &str,
        write_until: Instant,
        read_until: Instant,
        attempt: &mut HeartbeatAttempt,
    ) -> Result<(Instant, Membership), HeartbeatError> {
        let (write, mut session) = timeout_at(
            write_until,
            self.write_heartbeat(instance_id, write_until, attempt),
        )
        .await
        .map_err(|_| HeartbeatError::Deadline)??;
        if !waiter_is_live(remaining_ns(write_until, Instant::now())) {
            return Err(HeartbeatError::Deadline);
        }
        // The write is settled. Confirm its result without issuing a new
        // write merely because the reserved retry window began.
        attempt.readback_deadline(read_until);
        match write {
            HeartbeatWrite::Readback(expiry) => {
                attempt.enter("write_concern_read");
                let sample = self.heartbeat_read(read_until, Some(&mut session)).await?;
                verify_renewal(&sample, instance_id, expiry)?;
                Ok(sample)
            }
            HeartbeatWrite::Miss => {
                attempt.enter("validate_expiry");
                self.validate_member_expiry(instance_id).await?;
                Err(OwnershipError::Stale.into())
            }
            HeartbeatWrite::Applied => {
                attempt.enter("membership_read");
                self.heartbeat_read(read_until, None).await
            }
        }
    }

    // formal: core — Send one heartbeat command with the time that is left after the reply margin. | MongoDB driver and tokio clock | The server ends the command at its own time limit. | agent_ownership::member_store_rules::heartbeat_budget_ms
    async fn write_heartbeat(
        &self,
        instance_id: &str,
        until: Instant,
        attempt: &mut HeartbeatAttempt,
    ) -> Result<(HeartbeatWrite, S), HeartbeatError> {
        if !waiter_is_live(remaining_ns(until, Instant::now())) {
            return Err(HeartbeatError::Deadline);
        }
        attempt.enter("member_admission");
        let permit = self
            .admit_member_write(instance_id, until, "heartbeat")
            .await
            .map_err(|_| HeartbeatError::Deadline)?;
        attempt.enter("start_session");
        let session = self.client.start_session().await.map_err(unavailable)?;
        let mut session = S::from(session);
        attempt.enter("write_budget");
        let remaining = until.saturating_duration_since(Instant::now());
        let max_time_ms =
            heartbeat_budget_ms(remaining.as_millis()).ok_or(HeartbeatError::Deadline)?;
        let (mut filter, change) = member_update(instance_id, false);
        filter.insert("draining", false);
        // Use one command without automatic retry so a code 50 reply settles
        // this attempt. A retry could mask an earlier ambiguous write.
        let command = doc! {
            "findAndModify": self.members.name(),
            "query": filter,
            "update": change,
            "new": true,
            "fields": {"_id": 1_i32, "expires_at": 1_i32},
            "upsert": false,
            "maxTimeMS": max_time_ms,
            "writeConcern": {"w": "majority"},
        };
        attempt.enter("write");
        let write = S::run(
            permit.map(|permit| S::hold(vec![permit], &session)),
            async {
                let write = MemberWrite {
                    operation: "heartbeat",
                    member: instance_id,
                    prior_member: None,
                    owner: None,
                };
                let trace = S::trace_write(write, session.id());
                S::observe_write(
                    trace,
                    async {
                        let reply = self
                            .database
                            .run_command(command)
                            .session(&mut *session)
                            .await?;
                        if let Some(expiry) = unconfirmed_expiry(&reply, instance_id) {
                            return Ok(HeartbeatWrite::Readback(expiry));
                        }
                        heartbeat_reply(reply, instance_id)
                    },
                    |write| u64::from(!matches!(write, HeartbeatWrite::Miss)),
                )
                .await
            },
            |result| result.as_ref().err().is_none_or(time_limit_ended),
        )
        .await
        .map_err(|error| {
            attempt.driver_code = driver_code(&error);
            if time_limit_ended(&error) {
                HeartbeatError::Deadline
            } else {
                unavailable(error).into()
            }
        })?;
        Ok((write, session))
    }

    // formal: core — Read the membership for at most one heartbeat interval. | MongoDB driver and tokio clock | The timeout bounds the wait itself. | agent_ownership::member_store_rules::heartbeat_read_ns
    async fn heartbeat_read(
        &self,
        until: Instant,
        session: Option<&mut ClientSession>,
    ) -> Result<(Instant, Membership), HeartbeatError> {
        let started = Instant::now();
        // A server clock sampled late in a stalled read can consume the
        // next tick's owner budget. Let the coordinator retry the full
        // heartbeat under its existing lease instead of aging that sample.
        let left = until.saturating_duration_since(started);
        let remaining = heartbeat_read_ns(left.as_nanos())
            .map(Duration::from_nanos)
            .ok_or(HeartbeatError::Deadline)?;
        let cutoff = started + remaining;
        let proof = session.map(|session| (session, remaining));
        let membership = timeout_at(cutoff, self.read_membership(proof))
            .await
            .map_err(|_| HeartbeatError::Deadline)??;
        if !waiter_is_live(remaining_ns(cutoff, Instant::now())) {
            return Err(HeartbeatError::Deadline);
        }
        Ok((started, membership))
    }

    // formal: no decision — Check that a stored expiry can be read.
    async fn validate_member_expiry(&self, instance_id: &str) -> Result<(), OwnershipError> {
        self.members
            .find_one(doc! {"_id": instance_id})
            .projection(doc! {"expires_at": 1})
            .read_concern(ReadConcern::majority())
            .selection_criteria(ReadPreference::Primary.into())
            .max_time(Duration::from_millis(STORE_DEADLINE_MS))
            .await
            .map_err(unavailable)
            .and_then(|row| {
                let expires_at = row.as_ref().map(|row| row.get_datetime("expires_at"));
                expires_at.transpose().map(|_| ()).map_err(invalid)
            })
    }
}

// formal: core — Return the remaining time of a matching row while it is still live. | MongoDB driver | The server subtracts its own clock. | agent_ownership::member_store_rules::live_remaining_ms
pub(super) async fn stored_remaining_ms(
    collection: &Collection<Document>,
    filter: Document,
) -> Result<u64, OwnershipError> {
    let row = collection
        .find_one(filter)
        .projection(doc! {
            "_id": 0, "remaining_ms": {"$subtract": ["$expires_at", "$$NOW"]},
        })
        .await
        .map_err(unavailable)?
        .ok_or(OwnershipError::Stale)?;
    live_remaining_ms(row.get_i64("remaining_ms").map_err(invalid)?).ok_or(OwnershipError::Stale)
}

// formal: no decision — Build the filter of a live member and the update of its lease.
fn member_update(instance_id: &str, draining: bool) -> (Document, Vec<Document>) {
    let filter = doc! {
        "_id": instance_id, "protocol": i64::from(PROTOCOL_VERSION),
        "$expr": {"$and": [
            {"$eq": [{"$type": "$expires_at"}, "date"]},
            {"$gt": ["$expires_at", "$$NOW"]},
        ]},
    };
    let change = vec![doc! {"$set": {
        "expires_at": {"$add": ["$$NOW", MEMBER_LEASE_MS as i64]},
        "draining": draining,
    }}];
    (filter, change)
}

/// Whether the store itself ended this command at its time limit.
// formal: core — Read the command code of a driver error. | MongoDB driver | The driver supplies the row. | agent_ownership::member_store_rules::heartbeat_has_ended
fn time_limit_ended(error: &Error) -> bool {
    heartbeat_has_ended(match error.kind.as_ref() {
        ErrorKind::Command(reply) => Some(reply.code),
        _ => None,
    })
}

// Only a matched post-image with an operation timestamp can be verified by
// a causal majority read on this session. Never resubmit the write.
// formal: core — Take the written expiry from a reply whose write concern is still unclear. | MongoDB driver | The driver supplies the row. | agent_ownership::member_store_rules::readback_expiry
fn unconfirmed_expiry(reply: &Document, instance_id: &str) -> Option<i64> {
    let concern = reply.get_document("writeConcernError").ok()?;
    let value = reply.get_document("value").ok()?;
    let expires_at = value.get_datetime("expires_at").ok();
    readback_expiry(
        concern.get_i32("code").ok(),
        reply.contains_key("errorLabels"),
        reply.get_timestamp("operationTime").ok().map(|at| at.time),
        value.get_str("_id").ok(),
        instance_id,
        expires_at.map(|at| at.timestamp_millis()),
    )
}

// formal: core — Compare the majority view with the written expiry. | MongoDB driver and tokio clock | The view and its server time come from one read. | agent_ownership::member_store_rules::renewal_proof
fn verify_renewal(
    (started, view): &(Instant, Membership),
    instance_id: &str,
    expiry: i64,
) -> Result<(), HeartbeatError> {
    let member = view
        .members
        .iter()
        .find(|row| row.instance_id == instance_id)
        .map(|row| (row.draining, row.expires_at_ms));
    match renewal_proof(member, view.now_ms, expiry, started.elapsed().as_millis()) {
        RenewalProof::Confirmed => Ok(()),
        RenewalProof::Gone => Err(OwnershipError::Stale.into()),
        RenewalProof::Unproved => Err(HeartbeatError::Deadline),
    }
}

// formal: core — Read whether the heartbeat matched the named member. | MongoDB driver | The driver supplies the row. | agent_ownership::member_store_rules::heartbeat_match
fn heartbeat_reply(reply: Document, instance_id: &str) -> mongodb::error::Result<HeartbeatWrite> {
    if reply.contains_key("writeConcernError") {
        let concern: WriteConcernError = mongodb::bson::deserialize_from_document(
            reply.get_document("writeConcernError")?.clone(),
        )?;
        return Err(ErrorKind::Write(WriteFailure::WriteConcernError(concern)).into());
    }
    let value = match reply.get("value") {
        Some(Bson::Null) => HeartbeatValue::Null,
        Some(Bson::Document(member)) => member
            .get_str("_id")
            .map_or(HeartbeatValue::Other, HeartbeatValue::Member),
        _ => HeartbeatValue::Other,
    };
    match heartbeat_match(value, instance_id) {
        HeartbeatMatch::Miss => Ok(HeartbeatWrite::Miss),
        HeartbeatMatch::Applied => Ok(HeartbeatWrite::Applied),
        HeartbeatMatch::Unexpected => Err(Error::custom("unexpected membership heartbeat reply")),
    }
}

#[cfg(test)]
#[test]
fn heartbeat_readback_requires_the_exact_live_post_image() {
    let mut sample = (
        Instant::now(),
        Membership {
            now_ms: 10,
            members: vec![Member {
                instance_id: "local".into(),
                protocol: PROTOCOL_VERSION,
                relay_address: "http://example.test:8080".into(),
                draining: false,
                expires_at_ms: 2010,
                owned_agents: 0,
                max_owned_agents: 1,
            }],
        },
    );
    verify_renewal(&sample, "local", 2010).unwrap();
    assert!(verify_renewal(&sample, "local", 2011).is_err());
    assert!(verify_renewal(&sample, "peer", 2010).is_err());
    sample.1.members[0].draining = true;
    assert!(verify_renewal(&sample, "local", 2010).is_err());
    sample.1.members[0].draining = false;
    sample.0 -= Duration::from_millis(2000);
    assert!(verify_renewal(&sample, "local", 2010).is_err());
    sample.0 = Instant::now();
    sample.1.now_ms = 2010;
    assert!(verify_renewal(&sample, "local", 2010).is_err());
}

#[cfg(test)]
#[test]
fn heartbeat_requires_a_positive_whole_millisecond_after_the_response_margin() {
    let budget = |micros| heartbeat_budget_ms(Duration::from_micros(micros).as_millis());
    assert_eq!(budget(250_000), None);
    assert_eq!(budget(250_999), None);
    assert_eq!(budget(251_000), Some(1));
}

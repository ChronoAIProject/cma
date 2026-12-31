use super::*;
use crate::store::member_write_diagnostics::MemberWrite;
use crate::store::transaction_terminal::{
    with_member_permit, with_member_permit_until_settled, AdmittedTransaction,
};
use cma_operation_runner::agent_ownership::heartbeat_diagnostics::{
    HeartbeatAttempt, MONGO_MAX_TIME_MS_EXPIRED,
};
use cma_operation_runner::agent_ownership::membership_lifecycle::{
    lifecycle_collection, prior_incarnation_write, LifecycleCollections,
};
use layer2_core::agent_ownership::{HEARTBEAT_INTERVAL_MS, STORE_DEADLINE_MS};
use mongodb::bson::Bson;
use mongodb::error::{Error, ErrorKind, WriteConcernError, WriteFailure};
use mongodb::options::{ReadConcern, ReadPreference};
use std::fs::OpenOptions;
use std::time::Duration;
use tokio::time::{timeout_at, Instant};

const HEARTBEAT_RESPONSE_MARGIN: Duration = Duration::from_millis(250);

// formal: no decision — Apply the kernel's no-follow flag on Unix to the exact lock options.
fn configure_incarnation_lock_open(options: &mut OpenOptions) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(not(unix))]
    let _ = options;
}

#[cfg(all(test, unix))]
#[test]
fn incarnation_lock_open_refuses_a_symlink() {
    let directory = std::env::temp_dir().join(format!("cma-incarnation-open-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&directory).unwrap();
    let target = directory.join("existing");
    let lock = directory.join("lock");
    std::fs::write(&target, b"existing lock bytes").unwrap();
    std::os::unix::fs::symlink(&target, &lock).unwrap();
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true);
    configure_incarnation_lock_open(&mut options);
    let error = options.open(&lock).unwrap_err();
    let existing = std::fs::read(&target).unwrap();
    std::fs::remove_dir_all(&directory).unwrap();
    assert_eq!(error.raw_os_error(), Some(libc::ELOOP));
    assert_eq!(existing, b"existing lock bytes");
}

enum HeartbeatWrite {
    Miss,
    Applied,
    Readback(i64),
}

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
        self.read_membership(None).await
    }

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

    pub(crate) async fn watch_membership_transitions(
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
            let member = member_from(row.get_document("member").map_err(invalid)?)?;
            if member.instance_id != instance_id {
                return Err(invalid("unexpected member identity in expiry proof"));
            }
            if member.protocol != PROTOCOL_VERSION {
                return Err(OwnershipError::IncompatibleProtocol);
            }
            let server_now = row.get_datetime("server_now").map_err(invalid)?;
            if member.expires_at_ms > server_now.timestamp_millis() {
                return Ok(false);
            }
        }
        self.current_membership().await?;
        Ok(true)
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
        let now_ms = self
            .server_now_with(|error| {
                // This read is before any registration write. An unavailable
                // insert or heartbeat may have committed and is left unclassified.
                crate::startup::observe_mongo_startup_error(&error);
                unavailable(error)
            })
            .await?;
        let expires_at = now_ms
            .checked_add(MEMBER_LEASE_MS as i64)
            .ok_or_else(|| invalid("membership time overflow"))?;
        let incarnation = super::incarnation::claim_process_incarnation(
            &member.instance_id,
            configure_incarnation_lock_open,
        );
        let mut row = doc! {
            "_id": &member.instance_id, "document_schema_version": 1_i64,
            "protocol": i64::from(member.protocol),
            "relay_address": &member.relay_address,
            "draining": false, "owned_agents": 0_i64,
            "max_owned_agents": i64::from(member.max_owned_agents),
            "expires_at": mongodb::bson::DateTime::from_millis(expires_at),
        };
        if let super::incarnation::IncarnationClaim::Acquired(ref claim) = incarnation {
            row.insert("pod_uid", &claim.pod_uid);
            row.insert("container_incarnation", &claim.container_incarnation);
        }
        let mut target_members = vec![member.instance_id.as_str()];
        let prior_target = match &incarnation {
            super::incarnation::IncarnationClaim::Acquired(claim) => {
                claim.prior.as_ref().map(|prior| {
                    target_members.push(prior.instance_id.as_str());
                    (
                        claim.pod_uid.as_str(),
                        claim.container_incarnation.as_str(),
                        prior.instance_id.as_str(),
                        prior.container_incarnation.as_str(),
                    )
                })
            }
            super::incarnation::IncarnationClaim::Unavailable => None,
        };
        // Supersede a proved-terminated prior incarnation first so surviving replicas
        // observe its departure before this restarted pod enters the active ring.
        let mut superseded_prior = false;
        if let Some((pod_uid, _, prior_id, prior_incarnation)) = prior_target {
            let (filter, update) =
                prior_incarnation_write(&member.instance_id, pod_uid, prior_id, prior_incarnation, now_ms);
            superseded_prior = self
                .close_member(prior_id, filter, update.into(), "register_expire_prior")
                .await?;
            if superseded_prior {
                tokio::time::sleep(Duration::from_millis(400)).await;
                if let Ok(fresh_now) = self.server_now().await {
                    if let Some(fresh_exp) = fresh_now.checked_add(MEMBER_LEASE_MS as i64) {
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
            if timeout_at(deadline, crate::store::contention::backoff(attempt))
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
            let mut session = crate::store::transaction_terminal::GuardedSession::from(session);
            let admission =
                (!permits.is_empty()).then(|| AdmittedTransaction::with_permits(permits, &session));
            let step = with_member_permit(admission, async {
                let trace = MemberWrite::start(
                    "register",
                    &member.instance_id,
                    None,
                    None,
                    Some(session.id()),
                );
                trace
                    .observe_match(
                        self.members.insert_one(row.clone()).session(&mut session),
                        |_| 1,
                    )
                    .await?;
                Ok::<(), Error>(())
            })
            .await;
            match step {
                Ok(()) => break,
                Err(error) if crate::store::driver_code(&error) == Some(112) => attempt += 1,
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
        if !membership.members.iter().any(|row| {
            row.instance_id == member.instance_id && !row.draining && row.is_live(membership.now_ms)
        }) {
            return Err(OwnershipError::Stale);
        }
        Ok(membership)
    }

    pub(super) async fn drain_member(
        &self,
        instance_id: &str,
    ) -> Result<Membership, OwnershipError> {
        let (filter, change) = membership_update(instance_id, true);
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
    async fn close_member(
        &self,
        instance: &str,
        filter: Document,
        change: mongodb::options::UpdateModifications,
        operation: &'static str,
    ) -> Result<bool, OwnershipError> {
        use crate::store::transaction_terminal::GuardedTerminal as _;
        let deadline = Instant::now() + Duration::from_millis(STORE_DEADLINE_MS);
        let mut attempt = 0;
        loop {
            if timeout_at(deadline, crate::store::contention::backoff(attempt))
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
            let mut session = crate::store::transaction_terminal::GuardedSession::from(session);
            let admission = permit.map(|p| AdmittedTransaction::new(p, &session));
            let result = with_member_permit(admission, async {
                start_transaction(&mut session).await?;
                let staged = async {
                    self.open_with_read(instance, &mut session).await?;
                    let trace =
                        MemberWrite::start(operation, instance, None, None, Some(session.id()));
                    let closed = trace
                        .observe(
                            self.members
                                .update_one(filter.clone(), change.clone())
                                .session(&mut session),
                        )
                        .await?;
                    if closed.matched_count == 0 {
                        return Ok::<_, Error>(false);
                    }
                    self.owners
                        .update_many(
                            doc! {"instance_id": instance},
                            doc! {"$inc": {"effect_revision": 1_i64}},
                        )
                        .session(&mut session)
                        .await?;
                    Ok(true)
                }
                .await;
                match staged {
                    Ok(true) => Ok(Some(commit_transaction(&mut session).await)),
                    Ok(false) => {
                        session.abort_guarded().await?;
                        Ok(None)
                    }
                    Err(error) => {
                        let _ = session.abort_guarded().await;
                        Err(error)
                    }
                }
            })
            .await;
            match result {
                Ok(None) => return Ok(false),
                Ok(Some(CommitOutcome::Committed)) => return Ok(true),
                Ok(Some(CommitOutcome::Retry(_))) => attempt += 1,
                Err(error) if known_aborted(&error) => attempt += 1,
                Err(error)
                | Ok(Some(CommitOutcome::Failed(error) | CommitOutcome::Unknown(error))) => {
                    return Err(unavailable(error))
                }
            }
        }
    }

    pub(super) async fn bounded_heartbeat(
        &self,
        instance_id: &str,
        write_until: Instant,
        read_until: Instant,
    ) -> Result<(Instant, Membership), HeartbeatError> {
        let mut attempt = HeartbeatAttempt::new(write_until);
        let result = timeout_at(read_until, async {
            let (write, mut session) = timeout_at(
                write_until,
                self.write_heartbeat(instance_id, write_until, &mut attempt),
            )
            .await
            .map_err(|_| HeartbeatError::Deadline)??;
            if Instant::now() >= write_until {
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
        })
        .await
        .unwrap_or(Err(HeartbeatError::Deadline))
        .and_then(|sample| {
            (Instant::now() < read_until)
                .then_some(sample)
                .ok_or(HeartbeatError::Deadline)
        });
        attempt.finish(result.as_ref().err());
        result
    }

    async fn write_heartbeat(
        &self,
        instance_id: &str,
        until: Instant,
        attempt: &mut HeartbeatAttempt,
    ) -> Result<
        (
            HeartbeatWrite,
            crate::store::transaction_terminal::GuardedSession,
        ),
        HeartbeatError,
    > {
        if until <= Instant::now() {
            return Err(HeartbeatError::Deadline);
        }
        attempt.enter("member_admission");
        let permit = self
            .admit_member_write(instance_id, until, "heartbeat")
            .await
            .map_err(|_| HeartbeatError::Deadline)?;
        attempt.enter("start_session");
        let session = self.client.start_session().await.map_err(unavailable)?;
        let mut session = crate::store::transaction_terminal::GuardedSession::from(session);
        attempt.enter("write_budget");
        let max_time_ms = heartbeat_max_time_ms(until.saturating_duration_since(Instant::now()))
            .ok_or(HeartbeatError::Deadline)?;
        let (filter, change) = membership_update(instance_id, false);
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
        let write = with_member_permit_until_settled(
            permit.map(|permit| AdmittedTransaction::new(permit, &session)),
            async {
                let trace =
                    MemberWrite::start("heartbeat", instance_id, None, None, Some(session.id()));
                trace
                    .observe_match(
                        async {
                            let reply = self
                                .database
                                .run_command(command)
                                .session(&mut session)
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
            |result| match result {
                Ok(_) => true,
                Err(error) => {
                    matches!(error.kind.as_ref(), ErrorKind::Command(reply) if reply.code == MONGO_MAX_TIME_MS_EXPIRED)
                }
            },
        )
        .await
        .map_err(|error| {
            attempt.driver_code = crate::store::driver_code(&error);
            if matches!(error.kind.as_ref(), ErrorKind::Command(reply) if reply.code == MONGO_MAX_TIME_MS_EXPIRED) {
                HeartbeatError::Deadline
            } else {
                unavailable(error).into()
            }
        })?;
        Ok((write, session))
    }

    async fn heartbeat_read(
        &self,
        until: Instant,
        session: Option<&mut ClientSession>,
    ) -> Result<(Instant, Membership), HeartbeatError> {
        let started = Instant::now();
        // A server clock sampled late in a stalled read can consume the
        // next tick's owner budget. Let the coordinator retry the full
        // heartbeat under its existing lease instead of aging that sample.
        let cutoff = until.min(started + Duration::from_millis(HEARTBEAT_INTERVAL_MS));
        let remaining = cutoff.saturating_duration_since(started);
        if remaining.as_millis() == 0 {
            return Err(HeartbeatError::Deadline);
        }
        let proof = session.map(|session| (session, remaining));
        let membership = timeout_at(cutoff, self.read_membership(proof))
            .await
            .map_err(|_| HeartbeatError::Deadline)??;
        if Instant::now() >= cutoff {
            return Err(HeartbeatError::Deadline);
        }
        Ok((started, membership))
    }

    async fn validate_member_expiry(&self, instance_id: &str) -> Result<(), OwnershipError> {
        if let Some(row) = self
            .members
            .find_one(doc! {"_id": instance_id})
            .projection(doc! {"expires_at": 1})
            .read_concern(ReadConcern::majority())
            .selection_criteria(ReadPreference::Primary.into())
            .max_time(Duration::from_millis(STORE_DEADLINE_MS))
            .await
            .map_err(unavailable)?
        {
            row.get_datetime("expires_at").map_err(invalid)?;
        }
        Ok(())
    }
}

pub(super) async fn live_remaining_ms(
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
    u64::try_from(row.get_i64("remaining_ms").map_err(invalid)?)
        .ok()
        .filter(|remaining| *remaining > 0)
        .ok_or(OwnershipError::Stale)
}

fn membership_update(instance_id: &str, draining: bool) -> (Document, Vec<Document>) {
    let mut filter = doc! {
        "_id": instance_id, "protocol": i64::from(PROTOCOL_VERSION),
        "$expr": {"$and": [
            {"$eq": [{"$type": "$expires_at"}, "date"]},
            {"$gt": ["$expires_at", "$$NOW"]},
        ]},
    };
    if !draining {
        filter.insert("draining", false);
    }
    let change = vec![doc! {"$set": {
        "expires_at": {"$add": ["$$NOW", MEMBER_LEASE_MS as i64]},
        "draining": draining,
    }}];
    (filter, change)
}

fn heartbeat_max_time_ms(remaining: Duration) -> Option<i64> {
    let millis = remaining
        .checked_sub(HEARTBEAT_RESPONSE_MARGIN)?
        .as_millis();
    i64::try_from(millis).ok().filter(|&millis| millis > 0)
}

// Only a matched post-image with an operation timestamp can be verified by
// a causal majority read on this session. Never resubmit the write.
fn unconfirmed_expiry(reply: &Document, instance_id: &str) -> Option<i64> {
    let concern = reply.get_document("writeConcernError").ok()?;
    let value = reply.get_document("value").ok()?;
    reply.get_timestamp("operationTime").ok()?;
    if concern.get_i32("code").ok()? != 50
        || reply.contains_key("errorLabels")
        || value.get_str("_id").ok()? != instance_id
    {
        return None;
    }
    Some(value.get_datetime("expires_at").ok()?.timestamp_millis())
}

fn verify_renewal(
    (started, view): &(Instant, Membership),
    instance_id: &str,
    expiry: i64,
) -> Result<(), HeartbeatError> {
    let member = view
        .members
        .iter()
        .find(|row| row.instance_id == instance_id)
        .ok_or(OwnershipError::Stale)?;
    if member.draining || !member.is_live(view.now_ms) {
        return Err(OwnershipError::Stale.into());
    }
    if member.expires_at_ms != expiry
        || expiry.saturating_sub(view.now_ms) <= started.elapsed().as_millis() as i64
    {
        return Err(HeartbeatError::Deadline);
    }
    Ok(())
}

fn heartbeat_reply(reply: Document, instance_id: &str) -> mongodb::error::Result<HeartbeatWrite> {
    if reply.contains_key("writeConcernError") {
        let concern: WriteConcernError = mongodb::bson::deserialize_from_document(
            reply.get_document("writeConcernError")?.clone(),
        )?;
        return Err(ErrorKind::Write(WriteFailure::WriteConcernError(concern)).into());
    }
    match reply.get("value") {
        Some(Bson::Null) => Ok(HeartbeatWrite::Miss),
        Some(Bson::Document(member)) if member.get_str("_id").ok() == Some(instance_id) => {
            Ok(HeartbeatWrite::Applied)
        }
        _ => Err(Error::custom("unexpected membership heartbeat reply")),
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
    assert_eq!(heartbeat_max_time_ms(HEARTBEAT_RESPONSE_MARGIN), None);
    assert_eq!(
        heartbeat_max_time_ms(HEARTBEAT_RESPONSE_MARGIN + Duration::from_micros(999)),
        None
    );
    assert_eq!(
        heartbeat_max_time_ms(HEARTBEAT_RESPONSE_MARGIN + Duration::from_millis(1)),
        Some(1)
    );
}

pub(super) use cma_operation_runner::agent_ownership::membership_lifecycle::{
    lifecycle_renewal_sets, LifecycleRenewalSets,
};

pub(super) fn lifecycle_coll(resource: LifecycleResource) -> &'static str {
    lifecycle_collection(
        resource,
        LifecycleCollections {
            sandbox: super::super::sandbox_mongo::SANDBOXES,
            workspace: super::super::sandbox_mongo::WORKSPACES,
            agent: super::super::sandbox_mongo::AGENTS,
            outbox: "outbox_debts",
        },
    )
}

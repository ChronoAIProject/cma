//! Every worker mutation is conditional on its current, unexpired claim.
use super::{claims::LEASE, OperationError, ReadFields};
use layer2_core::{now_rfc3339, operation_keys::sandbox_shard_id, StoreError};
use mongodb::{
    bson::{doc, serialize_to_bson, Bson, DateTime, Document},
    options::{ReturnDocument, UpdateModifications},
    Collection,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::time::Duration;

pub mod rules;
use rules::*;

pub const MAX_EVENTS: i32 = 32;

/// One observed phase transition of an operation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LifecycleEvent {
    pub sequence: u64,
    pub phase: String,
    pub status: String,
    pub message: String,
    pub occurred_at: String,
}

/// One operation under a claim.
pub struct ClaimedOperation<'a, R: Send + Sync> {
    pub operations: &'a Collection<R>,
    pub fields: ReadFields<R>,
    /// Match the operation only while its claim is stored and has not ended.
    /// This checks custody and expiry at the write, including when a new
    /// worker acquired the operation while the command was queued.
    pub live: Document,
}

/// The repository access of one connection, pinned before anything is allocated.
pub struct AccessPin<'a> {
    pub owner: &'a str,
    pub commit: &'a str,
    pub value: Bson,
}

// formal: no decision — Report a claim that another worker has replaced or that has ended.
fn lost_claim() -> OperationError {
    OperationError::Refused(StoreError::RevisionConflict {
        expected: 0,
        actual: 1,
    })
}

// formal: blocked — Report a value that cannot be stored. | BSON serializer and Rust String | The text of the serializer is kept. | lifecycle_writes::an_unreadable_deadline_is_refused
fn malformed(error: impl std::fmt::Display) -> OperationError {
    OperationError::Refused(StoreError::Malformed(error.to_string()))
}

// formal: blocked — Borrow the compared fields of one event. | Rust String borrow | Both texts are borrowed and the number is copied. | lifecycle_writes::each_transition_is_recorded_once
fn facts(event: &LifecycleEvent) -> EventFacts<'_> {
    EventFacts {
        phase: &event.phase,
        status: &event.status,
        sequence: event.sequence,
    }
}

// formal: core — Put the operation back into the queue and give up the claim. | BSON update pipeline | Render the proved release plan with the original server clock. | agent_lifecycle_operations::writes::rules::release_claim
fn retry_fields(delay_ms: i64) -> Document {
    release_fields(release_claim::<Bson>(ClaimEnd::Retry(delay_ms)))
}

// formal: blocked — Encode the cleared custody and update time of a pipeline release. | BSON update pipeline | The selected fields and clock offset come from release_claim. | lifecycle_writes::a_retry_waits_longer_each_time
fn release_fields(plan: ClaimRelease<'_, Bson>) -> Document {
    let mut fields = doc! {
        "status": plan.status,
        "lease_token": Bson::Null,
        "lease_expires_at": Bson::Null,
        "op_lease.holder": Bson::Null, "op_lease.member_bound": Bson::Null,
        "updated_at": "$$NOW",
    };
    if let Some(retry_ms) = plan.retry_ms {
        fields.insert("retry_at", doc! {"$add": ["$$NOW", retry_ms]});
    }
    if let Some(connection) = plan.connection {
        fields.insert("connection", doc! {"$literal": connection});
    }
    fields
}

// formal: core — Retry a quota refusal only on the same claim without either child and at the captured refusal count. | BSON document | Render the proved guard before the atomic update. | agent_lifecycle_operations::writes::rules::quota_guard
fn quota_filter(mut live: Document, refusals: Option<u32>) -> Document {
    let guard = quota_guard(refusals);
    for child in guard.unallocated {
        live.insert(child, Bson::Null);
    }
    live.insert("sandbox_quota_refusals", guard.previous);
    live
}

/// Ordinary operations can bind once. Canary admission has already
/// bound its Sandbox, so either kind can only repeat an existing ID.
// formal: core — Match the exact bound Sandbox, or an unallocated ordinary claim. | BSON document | The array exclusion, exact ID and optional unallocated arm are rendered atomically. | agent_lifecycle_operations::writes::rules::sandbox_bind_guard
fn sandbox_filter(mut live: Document, sandbox: &str) -> Document {
    let guard = sandbox_bind_guard(sandbox);
    live.insert(
        "sandbox_id",
        doc! { "$not": { "$type": guard.refused_type } },
    );
    live.insert(
        "$or",
        [
            doc! { "sandbox_id": guard.id },
            doc! { (guard.required_absence): { "$exists": false }, "sandbox_id": Bson::Null },
        ],
    );
    live
}

// formal: core — Pin the exact allowed public repository on an unallocated claim. | BSON document | Apply the proved source requirements atomically. | agent_lifecycle_operations::writes::rules::repository_guard
fn public_filter(live: Document, pin: &Document) -> Document {
    repository_filter(
        live,
        repository_guard(RepositoryPin::Public(Bson::Document(pin.clone()))),
    )
}

// formal: core — Pin the requested commit on an unallocated claim that has no other commit. | BSON document | Apply the proved source requirements atomically. | agent_lifecycle_operations::writes::rules::repository_guard
fn commit_filter(live: Document, commit: &str) -> Document {
    repository_filter(live, repository_guard(RepositoryPin::Commit(commit)))
}

// formal: core — Pin the owner's exact repository access and commit before allocation. | BSON document | Apply the proved source requirements atomically. | agent_lifecycle_operations::writes::rules::repository_guard
fn access_filter(live: Document, pin: &AccessPin<'_>) -> Document {
    repository_filter(
        live,
        repository_guard(RepositoryPin::Access {
            owner: pin.owner,
            commit: pin.commit,
            pin: pin.value.clone(),
        }),
    )
}

// formal: blocked — Turn each pin-plan condition into a compare-and-set field. | BSON document | Empty or equal fields use a two-element list. | lifecycle_writes::each_pin_is_written_once_before_an_allocation
fn repository_filter(mut live: Document, guard: [Option<RepositoryField<Bson>>; 5]) -> Document {
    for field in guard.into_iter().flatten() {
        match field {
            RepositoryField::Unallocated => {
                live.insert("sandbox_id", Bson::Null);
            }
            RepositoryField::Owner(owner) => {
                live.insert("owner", owner);
            }
            RepositoryField::Commit(commit) => {
                live.insert(
                    "repository_commit",
                    doc! {"$in": [Bson::Null, Bson::String(commit.into())]},
                );
            }
            RepositoryField::NoCommit => {
                live.insert("repository_commit", Bson::Null);
            }
            RepositoryField::PublicBehavior => {
                live.insert(
                    "input.behavior",
                    doc! {"$in": ["repository_choice", "public_repository"]},
                );
            }
            RepositoryField::Public(pin) => {
                live.insert("public_repository", doc! {"$in": [Bson::Null, pin]});
            }
            RepositoryField::NoPublic => {
                live.insert("public_repository", Bson::Null);
            }
            RepositoryField::Access(pin) => {
                live.insert("repository_access_pin", doc! {"$in": [Bson::Null, pin]});
            }
            RepositoryField::NoAccess => {
                live.insert("repository_access_pin", Bson::Null);
            }
        }
    }
    live
}

/// The outcome of an operation that has started its Agent.
// formal: core — Record the Agent and its receipt, and remove its claim. | BSON document and clock | Apply the proved success fields and clear the holder and member-bound fields. | agent_lifecycle_operations::writes::rules::release_claim
pub fn success_update(agent: &str, receipt: Bson) -> Document {
    let plan = release_claim(ClaimEnd::Success(agent, receipt));
    doc! { "$set": { "status": plan.status, "phase": plan.phase,
    "agent_id": plan.agent, "terminal_receipt": plan.receipt,
    "lease_token": Bson::Null, "lease_expires_at": Bson::Null, "connection": Bson::Null,
    "updated_at": DateTime::now() },
    "$unset": { "op_lease.holder": "", "op_lease.member_bound": "" } }
}

// formal: core — Append only the transitions that no stored or newly appended event has recorded. | Layer 2 clock | Number them in their order after the highest stored number. Also decided by agent_lifecycle_operations::writes::rules::highest_sequence, agent_lifecycle_operations::writes::rules::next_sequence. | agent_lifecycle_operations::writes::rules::progress_recorded
fn new_events(
    stored: &[LifecycleEvent],
    observations: &[(&str, &str, &str)],
) -> Result<Vec<LifecycleEvent>, OperationError> {
    let mut known: Vec<_> = stored.iter().map(facts).collect();
    let mut sequence = highest_sequence(&known);
    let mut appended = Vec::with_capacity(observations.len());
    for &(phase, status, message) in observations {
        if progress_recorded(&known, phase, status) {
            continue;
        }
        sequence = next_sequence(sequence)
            .ok_or_else(|| malformed("lifecycle event sequence exhausted"))?;
        known.push(EventFacts {
            phase,
            status,
            sequence,
        });
        appended.push(LifecycleEvent {
            sequence,
            phase: phase.into(),
            status: status.into(),
            message: message.into(),
            occurred_at: now_rfc3339(),
        });
    }
    Ok(appended)
}

impl<R: DeserializeOwned + Send + Sync + Unpin> ClaimedOperation<'_, R> {
    // formal: core — Refuse a write that found no operation under the claim. | MongoDB driver | One update under the filter of the caller. | agent_lifecycle_operations::writes::rules::claimed_write
    async fn write(
        &self,
        filter: Document,
        update: impl Into<UpdateModifications>,
    ) -> Result<(), OperationError> {
        let written = self.operations.update_one(filter, update).await?;
        Ok(claimed_write(written.matched_count)?)
    }

    /// Preserve all immutable input and admitted child IDs across transient
    /// dependency failures. Backoff is durable, bounded and claim-fenced.
    // formal: core — Wait longer after each attempt. | MongoDB driver | The server adds the delay to its own time. | agent_lifecycle_operations::writes::rules::retry_delay_ms
    pub async fn retry(self, attempts: u32) -> Result<(), OperationError> {
        let fields = retry_fields(retry_delay_ms(attempts));
        self.write(self.live.clone(), vec![doc! { "$set": fields }])
            .await
    }

    /// Whether the refusal of the quota was put back into the queue.
    // formal: core — Retry the first two refusals of the quota only. | MongoDB driver | A later refusal writes nothing. | agent_lifecycle_operations::writes::rules::quota_retry
    pub async fn retry_sandbox_quota(self, refusals: Option<u32>) -> Result<bool, OperationError> {
        let Some(retry) = quota_retry(refusals) else {
            return Ok(false);
        };
        let mut fields = retry_fields(retry.delay_ms);
        fields.insert("sandbox_quota_refusals", retry.refusals);
        let filter = quota_filter(self.live.clone(), refusals);
        self.write(filter, vec![doc! { "$set": fields }]).await?;
        Ok(true)
    }

    // formal: blocked — Extend the claim by one lease from the time of the server. | MongoDB driver and BSON document | The lease is a constant and the time comes from the server. | lifecycle_writes::a_renewed_claim_ends_one_lease_later
    pub async fn renew(self) -> Result<(), OperationError> {
        let update = vec![doc! { "$set": {
            "lease_expires_at": { "$add": ["$$NOW", LEASE.as_millis() as i64] },
            "updated_at": "$$NOW",
        } }];
        self.write(self.live.clone(), update).await
    }

    /// The time that is left until the parent must be ready. The first call starts it.
    // formal: core — Give the time that is left, and never more than the whole budget. | MongoDB driver and BSON getters | The server keeps the first deadline and reports its own time beside it. | agent_lifecycle_operations::writes::rules::ready_budget_ms
    pub async fn parent_ready_budget(self) -> Result<Duration, OperationError> {
        let deadline = doc! { "$cond": [
            { "$eq": [{ "$type": "$parent_ready_deadline_at" }, "missing"] },
            { "$add": ["$$NOW", READY_BUDGET_MS] },
            "$parent_ready_deadline_at",
        ] };
        let update = vec![doc! { "$set": { "parent_ready_deadline_at": deadline } }];
        let row = self
            .operations
            .clone_with_type::<Document>()
            .find_one_and_update(self.live, update)
            .return_document(ReturnDocument::After)
            .projection(doc! { "_id": 0, "parent_ready_deadline_at": 1, "authority_now": "$$NOW" })
            .await?
            .ok_or_else(lost_claim)?;
        let [Ok(deadline), Ok(now)] = ["parent_ready_deadline_at", "authority_now"]
            .map(|field| row.get_datetime(field).map(|date| date.timestamp_millis()))
        else {
            return Err(malformed("invalid parent readiness deadline"));
        };
        Ok(Duration::from_millis(ready_budget_ms(deadline, now)))
    }

    /// A leased worker records each observed phase transition once. Deriving
    /// the next sequence from retained events also supports operations admitted
    /// by older workers, whose four fixed event numbers had different timing.
    // formal: core — Accept one or two adjacent observations and write only new ones. | MongoDB driver and BSON serializer | Recheck the claim after the read. The comparison of all events protects them if another writer changes the history under the same token. | agent_lifecycle_operations::writes::rules::observations_fit
    pub async fn record_progress(
        self,
        observations: &[(&str, &str, &str)],
    ) -> Result<(), OperationError> {
        if !observations_fit(observations.len()) {
            return Err(malformed(
                "lifecycle progress requires one or two adjacent observations",
            ));
        }
        let current = self
            .operations
            .find_one(self.live.clone())
            .await?
            .ok_or_else(lost_claim)?;
        let recorded = (self.fields)(&current).events;
        let appended = new_events(recorded, observations)?;
        let Some(last) = appended.last() else {
            return Ok(());
        };
        let mut filter = self.live.clone();
        filter.insert("events", serialize_to_bson(recorded).map_err(malformed)?);
        let events = serialize_to_bson(&appended).map_err(malformed)?;
        let update = doc! {
            "$set": { "phase": &last.phase, "updated_at": DateTime::now() },
            "$push": { "events": { "$each": events, "$slice": -MAX_EVENTS } },
        };
        self.write(filter, update).await
    }

    // formal: blocked — Bind the operation to its Sandbox and the shard of that Sandbox. | MongoDB driver and BSON document | The identity is copied and its shard comes from the shared shard rule. | lifecycle_writes::a_sandbox_is_bound_once
    pub async fn mark_sandbox(self, sandbox: &str) -> Result<(), OperationError> {
        let update = doc! { "$set": {
            "sandbox_id": sandbox, "updated_at": DateTime::now(),
            "shard_id": i32::from(sandbox_shard_id(sandbox)),
        } };
        self.write(sandbox_filter(self.live.clone(), sandbox), update)
            .await
    }

    /// Record the immutable public source and its credential-free mode together.
    // formal: blocked — Pin the public source of the operation. | MongoDB driver and BSON document | The address and the commit are copied into one value. | lifecycle_writes::each_pin_is_written_once_before_an_allocation
    pub async fn pin_public_repository(
        self,
        url: &str,
        commit: &str,
    ) -> Result<(), OperationError> {
        let pin = doc! {"url": url, "commit": commit};
        let filter = public_filter(self.live.clone(), &pin);
        let update = doc! { "$set": {"public_repository": pin, "updated_at": DateTime::now()} };
        self.write(filter, update).await
    }

    /// Pin the original probe result before allocating or building profiles.
    // formal: blocked — Pin the commit of the operation. | MongoDB driver and BSON document | The commit is copied. | lifecycle_writes::each_pin_is_written_once_before_an_allocation
    pub async fn pin_repository_commit(self, commit: &str) -> Result<(), OperationError> {
        let filter = commit_filter(self.live.clone(), commit);
        let update =
            doc! { "$set": { "repository_commit": commit, "updated_at": DateTime::now() } };
        self.write(filter, update).await
    }

    // formal: blocked — Pin the repository access of the operation together with its commit. | MongoDB driver and BSON document | The pin and its commit are written together. | lifecycle_writes::each_pin_is_written_once_before_an_allocation
    pub async fn pin_repository_access(self, pin: AccessPin<'_>) -> Result<(), OperationError> {
        let filter = access_filter(self.live.clone(), &pin);
        let update = doc! { "$set": {
            "repository_access_pin": pin.value,
            "repository_commit": pin.commit,
            "updated_at": DateTime::now(),
        } };
        self.write(filter, update).await
    }

    // formal: blocked — Name the Agent of the operation. | MongoDB driver and BSON document | The identity is copied. | lifecycle_writes::a_lost_claim_writes_nothing
    pub async fn mark_agent(self, agent: &str) -> Result<(), OperationError> {
        let update = doc! { "$set": { "agent_id": agent, "updated_at": DateTime::now() } };
        self.write(self.live.clone(), update).await
    }

    // formal: core — Give up this claim and retry thirty seconds after the server time while waiting for the supplied connection. | BSON update pipeline and MongoDB driver | Keep the original live-claim filter and encode the connection literally. | agent_lifecycle_operations::writes::rules::release_claim
    pub async fn wait_for_connection(self, connection: Bson) -> Result<(), OperationError> {
        let fields = release_fields(release_claim(ClaimEnd::Connection(connection)));
        let update = vec![doc! {"$set": fields}];
        self.write(self.live.clone(), update).await
    }
}

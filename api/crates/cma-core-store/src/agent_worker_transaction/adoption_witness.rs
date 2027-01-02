//! Durable proof visible on the ordinary Agent reads through flag changes.
use crate::{
    agent_admission_errors::ApplyError,
    agent_log_segments::{incarnation, publication},
    agent_log_storage::publication_admission::{
        fingerprint, rules::Request, PublicationIdentity, PENDING_WORKER_PREFIX,
    },
};
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease,
    store::{AgentWorkMutation, SandboxStoreError},
    Agent, AgentLogEntry,
};
use mongodb::bson::{doc, Binary, Document};
use serde::{Deserialize, Serialize};
use std::time::{Duration, UNIX_EPOCH};

pub mod rules;
pub use rules::State;
use rules::{
    claim_blocked, expiry_ms, lease_time, log_positions, operation_matches, replacement_fence,
    replacement_permitted, source_current, source_match, startup_step, step_pending,
    witness_accepted, LeaseFacts, LeaseTime, Position, ReplacementFence, SourceMatch, StepFacts,
    StoredWitness,
};

pub const FIELD: &str = "pending_worker_log_adoption_v1";

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Witness {
    version: i64,
    pub state: State,
    pub expected_revision: u64,
    expected_seq: u64,
    fence: u64,
    expires_at: String,
    incarnation: String,
    pub lineage: Binary,
    source_digest: Binary,
    effect_digest: Binary,
    key: String,
    fingerprint: Binary,
    appended_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_event_seq: Option<u64>,
}

impl Witness {
    // formal: core — Bind the current Agent, its live lease and the exact operation in one admitted witness. | BSON, Serde and Layer 2 Agent | Digest the row and its effect and copy the original fields; only a lease with a readable end is bound. | agent_worker_transaction::adoption_witness::rules::expiry_ms
    pub fn new(
        current: &Agent,
        mutation: &AgentWorkMutation,
        lineage: Binary,
        operation: PublicationIdentity,
    ) -> Result<Self, ApplyError> {
        let lease = current.operation_lease().ok_or_else(unresolved)?;
        Ok(Self {
            version: 1,
            state: State::Admitted,
            expected_revision: mutation.expected_agent_revision,
            expected_seq: current.conversation.last_seq,
            fence: mutation.fence,
            expires_at: lease_expiry(lease).ok_or_else(unresolved)?,
            incarnation: incarnation(current),
            lineage,
            source_digest: publication::result_digest(current).map_err(ApplyError::Domain)?,
            effect_digest: effect_digest(current).map_err(ApplyError::Domain)?,
            key: operation.key,
            fingerprint: operation.fingerprint,
            appended_at: operation.appended_at,
            sandbox_event_seq: None,
        })
    }

    // formal: core — Read the stored witness, or nothing when the row has none. | BSON and Serde decoder | Decode the typed fields, render the expected key and parse both times. | agent_worker_transaction::adoption_witness::rules::witness_accepted
    pub fn read(row: &Document) -> Result<Option<Self>, ApplyError> {
        let Some(value) = row.get(FIELD) else {
            return Ok(None);
        };
        let marker: Self =
            mongodb::bson::deserialize_from_bson(value.clone()).map_err(|_| unresolved())?;
        let key = format!(
            "{PENDING_WORKER_PREFIX}{}:{}",
            marker.expected_revision, marker.fence
        );
        let stored = StoredWitness {
            version: marker.version,
            lineage: fingerprint(&marker.lineage),
            source: fingerprint(&marker.source_digest),
            effect: fingerprint(&marker.effect_digest),
            request: marker.request(),
            expires: layer2_core::seconds_from_rfc3339(&marker.expires_at),
            appended: layer2_core::seconds_from_rfc3339(&marker.appended_at),
        };
        if !witness_accepted(&stored, &key) {
            return Err(unresolved());
        }
        Ok(Some(marker))
    }

    // formal: blocked — Copy the original operation of this witness. | Rust String and BSON binary clone | The three stored values are cloned unchanged. | adoption_witness::a_retry_must_name_the_same_operation
    pub fn operation(&self) -> PublicationIdentity {
        PublicationIdentity {
            key: self.key.clone(),
            fingerprint: self.fingerprint.clone(),
            appended_at: self.appended_at.clone(),
        }
    }

    // formal: blocked — Borrow the original operation of this witness. | Rust String and BSON binary borrow | The three stored values are borrowed unchanged. | adoption_witness::a_retry_must_name_the_same_operation
    fn request(&self) -> Request<'_> {
        Request {
            key: &self.key,
            appended_at: &self.appended_at,
            digest: fingerprint(&self.fingerprint),
        }
    }

    // formal: blocked — Borrow the Agent position of this witness. | Rust String borrow | The text is borrowed and both numbers are copied. | adoption_witness::a_witness_continues_only_its_unchanged_agent
    fn position(&self) -> Position<'_> {
        Position {
            incarnation: &self.incarnation,
            revision: self.expected_revision,
            last_seq: self.expected_seq,
        }
    }

    // formal: core — Compare the lease end with the present time. | Layer 2 clock and time parser | Parse both times. | agent_worker_transaction::adoption_witness::rules::lease_time
    pub fn lease_live(&self) -> bool {
        lease_time(
            layer2_core::seconds_from_rfc3339(&self.expires_at),
            layer2_core::seconds_from_rfc3339(&layer2_core::now_rfc3339()),
        ) == LeaseTime::Open
    }

    // formal: core — Let a later attempt replace a retired witness. | Layer 2 Agent, BSON and SHA-256 | Digest the current effect and borrow both positions and the current fence. | agent_worker_transaction::adoption_witness::rules::replacement_permitted
    pub fn permits_replacement(&self, current: &Agent) -> bool {
        let agent = incarnation(current);
        let effect = effect_digest(current).ok();
        replacement_permitted(
            self.state,
            &self.position(),
            &position(current, &agent),
            (
                &fingerprint(&self.effect_digest),
                effect.as_ref().map(fingerprint).as_ref(),
            ),
            self.fence,
            current.operation_lease().map(|lease| lease.op_fence),
        )
    }

    // formal: core — Build the server's check of the same executing lease before both deadlines. | BSON aggregation and server clock | Compare only signed fields. | agent_worker_transaction::adoption_witness::rules::server_lease
    pub fn lease_server_expression(&self) -> Document {
        self.lease_predicate(rules::LeaseUse::Publish)
    }

    // formal: core — A readable lease that no longer permits publication can be retired. | BSON aggregation and server clock | The opposite time guard shares the typed fields of publication. | agent_worker_transaction::adoption_witness::rules::server_lease
    pub fn expired_server_expression(&self) -> Document {
        self.lease_predicate(rules::LeaseUse::Retire)
    }

    // formal: core — Encode an executing lease check or its inverse, guarded by usable field types. | BSON aggregation and server clock | Compare the two bounds with the same server clock and refuse unreadable evidence. | agent_worker_transaction::adoption_witness::rules::server_lease
    fn lease_predicate(&self, purpose: rules::LeaseUse) -> Document {
        let Some(plan) = rules::server_lease(self.fence, purpose) else {
            return doc! {"$literal": false};
        };
        let millis = doc! {"$toLong": "$$NOW"};
        let live = doc! {"$and": [
            {"$gt": ["$op_lease.lease_until_ms", millis.clone()]},
            {"$gt": ["$op_lease.deadline_at_ms", millis]},
        ]};
        let admits = match plan.purpose {
            rules::LeaseUse::Publish => live,
            rules::LeaseUse::Retire => doc! {"$not": [live]},
        };
        doc! {"$and": [
            {"$in": [{"$type": "$op_lease.op_fence"}, ["long", "int"]]},
            {"$eq": [{"$type": "$op_lease.phase"}, "string"]},
            {"$in": [{"$type": "$op_lease.lease_until_ms"}, ["long", "int"]]},
            {"$in": [{"$type": "$op_lease.deadline_at_ms"}, ["long", "int"]]},
            {"$eq": ["$op_lease.op_fence", plan.fence]},
            {"$eq": ["$op_lease.phase", "executing"]},
            admits,
        ]}
    }

    // formal: blocked — Encode the stored form of this witness. | BSON and Serde encoder | Every field keeps its name and type. | adoption_witness::a_stored_witness_keeps_its_exact_form
    pub fn document(&self) -> Result<Document, ApplyError> {
        mongodb::bson::serialize_to_document(self).map_err(|_| unresolved())
    }

    // formal: core — Require the same original operation. | Rust String and BSON binary borrow | Borrow both operations. | agent_worker_transaction::adoption_witness::rules::operation_matches
    pub fn require_operation(&self, operation: &PublicationIdentity) -> Result<(), ApplyError> {
        let given = Request {
            key: &operation.key,
            appended_at: &operation.appended_at,
            digest: fingerprint(&operation.fingerprint),
        };
        if !operation_matches(&self.request(), &given) {
            return Err(unresolved());
        }
        Ok(())
    }

    // formal: core — Require the original operation and then the unchanged Agent under its live lease. | Layer 2 Agent, clock and Rust text order | Digest the mutation, borrow the current lease and compare the two canonical time texts. | agent_worker_transaction::adoption_witness::rules::source_current
    pub fn require_source(
        &self,
        current: &Agent,
        mutation: &AgentWorkMutation,
    ) -> Result<(), ApplyError> {
        self.require_operation(&identity(mutation, &self.lineage)?)?;
        let agent = incarnation(current);
        let lease = current.operation_lease();
        let expires = lease.and_then(lease_expiry);
        if !source_current(
            self.state,
            &self.position(),
            (self.fence, &self.expires_at),
            &position(current, &agent),
            lease.map(|lease| lease_facts(lease, expires.as_deref())),
            &mutation.holder,
            &layer2_core::now_rfc3339(),
            |expires, now| expires > now,
        ) {
            return Err(unresolved());
        }
        Ok(())
    }

    // formal: core — Place the logs of the original mutation directly after the witnessed sequence. | Layer 2 log entry | Clone each log with its selected position and the original time. | agent_worker_transaction::adoption_witness::rules::log_positions
    pub fn logs(&self, mutation: &AgentWorkMutation) -> Result<Vec<AgentLogEntry>, ApplyError> {
        let positions = log_positions(
            self.expected_seq,
            mutation.agent_logs.len(),
            mutation.agent.conversation.last_seq,
        )
        .ok_or_else(unresolved)?;
        Ok(positions
            .into_iter()
            .zip(&mutation.agent_logs)
            .map(|(seq, kind)| AgentLogEntry {
                agent_id: mutation.agent.id.clone(),
                seq,
                appended_at: self.appended_at.clone(),
                kind: kind.clone(),
            })
            .collect())
    }

    // formal: core — Decide whether a retired witness still allows a new writer before its lineage is read. | Layer 2 Agent, BSON and SHA-256 | Digest the current effect and borrow both positions; a failed digest is returned only when it was needed. | agent_worker_transaction::adoption_witness::rules::replacement_fence
    pub fn replacement_fence(
        &self,
        current: &Agent,
        adoption: bool,
    ) -> Result<ReplacementFence, SandboxStoreError> {
        let agent = incarnation(current);
        let effect = effect_digest(current);
        let choice = replacement_fence(
            self.state,
            adoption,
            &self.position(),
            &position(current, &agent),
            (
                &fingerprint(&self.effect_digest),
                effect.as_ref().ok().map(fingerprint).as_ref(),
            ),
        );
        if choice == ReplacementFence::Unreadable {
            effect?;
        }
        Ok(choice)
    }
}

/// The original publication that one worker mutation asks for.
// formal: blocked — Name the operation of one worker mutation. | Rust formatting, Serde and SHA-256 | The key and the digest take the original fields in their original order. | adoption_witness::a_retry_must_name_the_same_operation
pub fn identity(
    mutation: &AgentWorkMutation,
    lineage: &Binary,
) -> Result<PublicationIdentity, ApplyError> {
    Ok(PublicationIdentity {
        key: format!(
            "{PENDING_WORKER_PREFIX}{}:{}",
            mutation.expected_agent_revision, mutation.fence
        ),
        fingerprint: publication::request_digest(&(
            PENDING_WORKER_PREFIX,
            &mutation.agent,
            &mutation.agent_logs,
            &mutation.sandbox_event,
            mutation
                .worktree
                .as_ref()
                .map(|v| (v.expected_revision, &v.worktree)),
            mutation.expected_agent_revision,
            &mutation.holder,
            mutation.fence,
            &mutation.appended_at,
            lineage,
        ))
        .map_err(ApplyError::Domain)?,
        appended_at: mutation.appended_at.clone(),
    })
}

// formal: blocked — Borrow the compared position of the current Agent. | Layer 2 Agent | The incarnation is borrowed and both numbers are copied. | adoption_witness::a_witness_continues_only_its_unchanged_agent
fn position<'a>(agent: &Agent, incarnation: &'a str) -> Position<'a> {
    Position {
        incarnation,
        revision: agent.revision,
        last_seq: agent.conversation.last_seq,
    }
}

// formal: blocked — Borrow the compared fields of the current lease. | Layer 2 operation lease | Both texts are borrowed and the fence is copied. | adoption_witness::a_witness_continues_only_its_unchanged_agent
fn lease_facts<'a>(lease: &'a ActiveOpLease, expires_at: Option<&'a str>) -> LeaseFacts<'a> {
    LeaseFacts {
        fence: lease.op_fence,
        owner: &lease.owner_member,
        expires_at,
    }
}

// formal: blocked — Name the state that decides whether a step is pending. | Layer 2 Agent | Each stored value is borrowed unchanged. | adoption_witness::only_an_executing_start_or_restart_is_pending
pub(super) fn step_facts(agent: &Agent) -> StepFacts<'_> {
    StepFacts {
        status: agent.status,
        operation: agent
            .operation_lease()
            .map(|lease| (lease.op_kind, lease.phase)),
        original_open: agent
            .work
            .original_open
            .as_ref()
            .map(|open| open.operation_id.as_str()),
        conversation: agent.conversation.conversation_id.as_deref(),
        stopping: agent
            .requested_stop_reason
            .as_ref()
            .map(|reason| reason.as_str()),
        deleted_at: agent.deleted_at.as_deref(),
    }
}

// formal: core — Report an executing Start with its original open. | Layer 2 Agent | Borrow the state of the step. | agent_worker_transaction::adoption_witness::rules::startup_step
pub fn startup_publication(agent: &Agent) -> bool {
    startup_step(&step_facts(agent))
}

// formal: core — Report whether a publication step is pending. | Layer 2 Agent | Borrow the state of the step. | agent_worker_transaction::adoption_witness::rules::step_pending
pub fn pending_step(agent: &Agent) -> bool {
    step_pending(&step_facts(agent))
}

// formal: blocked — Construct the fixed unresolved error. | Rust String conversion | The fixed text is copied into the shared error. | adoption_witness::a_stored_witness_keeps_its_exact_form
pub fn unresolved() -> ApplyError {
    ApplyError::Domain(unavailable())
}

// formal: blocked — Construct the fixed settlement error. | Rust String conversion | The fixed text is copied into the shared error. | adoption_witness::a_stored_witness_keeps_its_exact_form
pub fn unavailable() -> SandboxStoreError {
    SandboxStoreError::Unavailable(
        "Original Agent publication requires exact adoption settlement".into(),
    )
}

// formal: core — Report whether the stored witness blocks the next claim; only a pending step reads it. | BSON and Serde decoder | Read the witness of a pending step and pass its state. | agent_worker_transaction::adoption_witness::rules::claim_blocked
pub fn blocks_claim(
    adoption: bool,
    row: &Document,
    agent: &Agent,
) -> Result<bool, SandboxStoreError> {
    if !pending_step(agent) {
        return Ok(false);
    }
    let witness = Witness::read(row).map_err(|_| unavailable())?;
    Ok(claim_blocked(
        witness.map(|witness| witness.state),
        adoption,
    ))
}

// formal: core — Report whether the published row is still the witnessed source. | Layer 2 Agent, BSON and SHA-256 | Digest the row and borrow its lease; a failed digest is returned only when it was needed. | agent_worker_transaction::adoption_witness::rules::source_match
pub fn matches_source(witness: &Witness, agent: &Agent) -> Result<bool, ApplyError> {
    let current = incarnation(agent);
    let digest = publication::result_digest(agent);
    let lease = agent.operation_lease();
    let expires = lease.and_then(lease_expiry);
    let choice = source_match(
        &witness.position(),
        &position(agent, &current),
        (
            &fingerprint(&witness.source_digest),
            digest.as_ref().ok().map(fingerprint).as_ref(),
        ),
        (witness.fence, &witness.expires_at),
        lease.map(|lease| lease_facts(lease, expires.as_deref())),
    );
    if choice == SourceMatch::Unreadable {
        digest.map_err(ApplyError::Domain)?;
    }
    Ok(choice == SourceMatch::Matches)
}

// formal: core — Render the earlier end of one lease and its deadline. | Rust system time and Layer 2 time formatter | Render the selected milliseconds; a time that the clock cannot hold is absent. | agent_worker_transaction::adoption_witness::rules::expiry_ms
fn lease_expiry(lease: &ActiveOpLease) -> Option<String> {
    let millis = expiry_ms(lease.lease_until_ms, lease.deadline_at_ms)?;
    UNIX_EPOCH
        .checked_add(Duration::from_millis(millis))
        .map(layer2_core::rfc3339_at)
}

// formal: core — Report whether the lease had ended at the supplied time. | Layer 2 time parser | Parse both times. | agent_worker_transaction::adoption_witness::rules::lease_time
pub fn expired(witness: &Witness, now: &str) -> bool {
    lease_time(
        layer2_core::seconds_from_rfc3339(&witness.expires_at),
        layer2_core::seconds_from_rfc3339(now),
    ) == LeaseTime::Ended
}

// formal: core — Digest the Agent without its lease, fence, revision and update time. | Layer 2 Agent and digest encoder | Apply only the canonical volatile fields before serialization. | agent_worker_transaction::adoption_witness::rules::canonical_effect
fn effect_digest(agent: &Agent) -> Result<Binary, SandboxStoreError> {
    let mut agent = agent.clone();
    let fields = rules::canonical_effect();
    agent.work.lease = fields.lease;
    agent.work.next_fence = fields.fence;
    agent.revision = fields.revision;
    agent.updated_at = fields.updated_at;
    publication::request_digest(&agent)
}
